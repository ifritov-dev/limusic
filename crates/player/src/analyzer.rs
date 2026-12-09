//! A muted second decoder that turns what is playing into real frequency bands, for Home's wave.
//!
//! mpv does not hand out its decoded samples, so the only honest way to get per-band data is to
//! decode again. This follows the audible deck's own `path` and `time-pos`: when the file changes
//! it starts a decode of the same URL at the same position, and it seeks when the two drift. The
//! decode goes to a FIFO (`ao=pcm`), never to a device, so it is silent and independent of what
//! the user hears.
//!
//! Cost is one stream decode plus 32 Goertzel filters per 93 ms window (1.3 M multiply-adds a
//! second), which is why this is the only real-time analysis in the app.
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use libmpv2::Mpv;
use realfft::RealFftPlanner;

use crate::{new_mpv, Decks};

/// Log-spaced bands from 40 Hz to 12 kHz. 32 is enough for a 64-bar drawing after interpolation.
pub const BANDS: usize = 32;
const RATE: usize = 44_100;
const WINDOW: usize = 4096;
const LOW_HZ: f64 = 40.0;
const HIGH_HZ: f64 = 12_000.0;
const SILENCE_DB: f64 = -70.0;
const LOUD_DB: f64 = -18.0;

#[derive(Clone)]
pub struct Analyzer {
    bands: Arc<Mutex<[f32; BANDS]>>,
}

impl Analyzer {
    pub fn bands(&self) -> [f32; BANDS] {
        *self.bands.lock().unwrap()
    }
}

/// Start the supervisor. One per player: it creates decoders as tracks change and never runs when
/// nothing is playing.
pub fn spawn(decks: Arc<Decks>, cache_dir: &str) -> Analyzer {
    let bands = Arc::new(Mutex::new([0.0f32; BANDS]));
    let out = bands.clone();
    let dir = Path::new(cache_dir).join("analyzer");
    let _ = std::fs::create_dir_all(&dir);
    std::thread::Builder::new()
        .name("wave-analyzer".into())
        .spawn(move || supervise(decks, dir, bands))
        .expect("spawn wave analyzer");
    Analyzer { bands: out }
}

/// Follow the audible deck: start a decode when its file changes, keep pause and position in step.
fn supervise(decks: Arc<Decks>, dir: PathBuf, bands: Arc<Mutex<[f32; BANDS]>>) {
    let mut worker: Option<Worker> = None;
    let mut failed: Option<String> = None;
    let mut last_frames = 0usize;
    let mut last_data = std::time::Instant::now();
    let mut last_trace = std::time::Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(120));
        let mpv = decks.active_mpv();
        let path = mpv.get_property::<String>("path").ok();
        let paused = mpv.get_property::<bool>("pause").unwrap_or(false);
        let pos = mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let Some(path) = path else {
            if worker.take().is_some() {
                *bands.lock().unwrap() = [0.0; BANDS];
            }
            continue;
        };
        let reuse = worker.as_ref().is_some_and(|w| w.path == path);
        if !reuse {
            last_frames = 0;
            last_data = std::time::Instant::now();
            worker = Worker::start(&dir, &path, pos, paused, bands.clone());
            if worker.is_none() && failed.as_deref() != Some(path.as_str()) {
                tracing::warn!(path = %path, "wave analyzer could not start");
                failed = Some(path.clone());
            }
            continue;
        }
        if let Some(w) = &worker {
            let drift = w.position() - pos;
            // The decoder runs faster than real time and the FIFO never pushes back, so hold it
            // while it is ahead; the deadband keeps it from flapping around the deck's position.
            w.set_pause(paused || (drift > 1.0 && drift < 3.0));
            if drift < -1.5 || drift > 3.0 {
                w.seek(pos);
            }
            // A stalled decode (a throttled second stream, an expired URL) stops the FIFO without
            // an error, which would freeze the bars until the track changes. Drop it and the next
            // pass opens a fresh one at the deck's position.
            let frames = w.frames.load(Ordering::Relaxed);
            if frames != last_frames {
                last_frames = frames;
                last_data = std::time::Instant::now();
            } else if last_data.elapsed() > Duration::from_secs(2) {
                tracing::warn!(path = %path, "wave analyzer stalled, restarting");
                worker = None;
                continue;
            }
            if last_trace.elapsed() > Duration::from_secs(2) {
                last_trace = std::time::Instant::now();
                tracing::debug!(
                    deck_pos = pos,
                    worker_pos = w.position(),
                    frames = w.frames.load(Ordering::Relaxed),
                    peak = bands.lock().unwrap().iter().fold(0.0f32, |m, v| m.max(*v)),
                    "wave analyzer"
                );
            }
        }
    }
}

struct Worker {
    path: String,
    mpv: Arc<Mpv>,
    stop: Arc<AtomicBool>,
    fifo: PathBuf,
    frames: Arc<AtomicUsize>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    fn start(
        dir: &Path,
        path: &str,
        pos: f64,
        paused: bool,
        bands: Arc<Mutex<[f32; BANDS]>>,
    ) -> Option<Self> {
        let fifo = dir.join(format!("wave-{}.fifo", std::process::id()));
        let _ = std::fs::remove_file(&fifo);
        if !mkfifo(&fifo) {
            return None;
        }
        let mpv = new_mpv(dir.to_str()?).ok()?;
        // No Home tap on the analyzer itself: it decodes to PCM, it never plays.
        mpv.command("af", &["set", ""]).ok();
        for (key, value) in [
            ("ao", "pcm"),
            ("ao-pcm-file", fifo.to_str()?),
            ("ao-pcm-waveheader", "no"),
            ("audio-samplerate", "44100"),
            ("audio-channels", "mono"),
            ("audio-display", "no"),
            ("pause", if paused { "yes" } else { "no" }),
        ] {
            if mpv.set_property(key, value).is_err() {
                let _ = std::fs::remove_file(&fifo);
                return None;
            }
        }
        // Late-decoding platforms want float explicitly; `floatp` is the native flavour.
        if mpv.set_property("audio-format", "floatp").is_err() {
            let _ = mpv.set_property("audio-format", "float");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicUsize::new(0));
        let reader = {
            let (fifo, stop, bands, count) =
                (fifo.clone(), stop.clone(), bands.clone(), frames.clone());
            std::thread::Builder::new()
                .name("wave-reader".into())
                .spawn(move || read_pcm(&fifo, &stop, &bands, &count))
                .ok()
        };
        let args = crate::loadfile_args(
            path,
            (pos > 0.0).then_some(pos),
            crate::hls_opts(path),
            crate::loadfile_has_index(&mpv),
        );
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = mpv.command("loadfile", &refs) {
            tracing::debug!(path = %path, error = %e, "wave analyzer load rejected");
            let _ = std::fs::remove_file(&fifo);
            return None;
        }
        Some(Self { path: path.to_owned(), mpv: Arc::new(mpv), stop, fifo, frames, reader })
    }

    fn position(&self) -> f64 {
        self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0)
    }

    fn set_pause(&self, paused: bool) {
        let _ = self.mpv.set_property("pause", paused);
    }

    fn seek(&self, pos: f64) {
        let _ = self.mpv.set_property("time-pos", pos);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.mpv.command("quit", &[]);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = std::fs::remove_file(&self.fifo);
    }
}

fn mkfifo(path: &Path) -> bool {
    let Some(c) = CString::new(path.to_string_lossy().as_bytes()).ok() else {
        return false;
    };
    // Safe: a NUL-terminated path we own; mode is a plain constant.
    unsafe { libc::mkfifo(c.as_ptr(), 0o600) == 0 }
}

/// Read the decoder's raw f32 mono PCM and keep the band array current.
fn read_pcm(
    fifo: &Path,
    stop: &AtomicBool,
    bands: &Mutex<[f32; BANDS]>,
    frames: &AtomicUsize,
) {
    let Some(c) = CString::new(fifo.to_string_lossy().as_bytes()).ok() else {
        return;
    };
    // Read-write and non-blocking: a reader-only open would block until mpv starts writing, and a
    // write-end reader returns EOF the moment it stops. This keeps the fd usable across both.
    // Safe: a NUL-terminated path, plain flags.
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
    if fd < 0 {
        return;
    }
    let mut pending: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut buf = [0u8; 16 * 1024];
    while !stop.load(Ordering::Relaxed) {
        // Safe: writing into a stack buffer of known size.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            pending.extend_from_slice(&buf[..n as usize]);
            let frame = WINDOW * 4;
            while pending.len() >= frame {
                let samples: [f32; WINDOW] = std::array::from_fn(|i| {
                    let at = i * 4;
                    f32::from_ne_bytes([
                        pending[at],
                        pending[at + 1],
                        pending[at + 2],
                        pending[at + 3],
                    ])
                });
                pending.drain(..frame);
                frames.fetch_add(1, Ordering::Relaxed);
                let next = analyze(&samples);
                let mut current = bands.lock().unwrap();
                for (band, fresh) in current.iter_mut().zip(next) {
                    let speed = if fresh > *band { 0.9 } else { 0.3 };
                    *band += (fresh - *band) * speed;
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    // Safe: closing the descriptor we opened above.
    unsafe { libc::close(fd) };
}

/// 32 log-spaced band levels, 0..1, from one Hann-windowed frame. Energy is summed over every
/// FFT bin a band covers, not sampled at its centre, so a tone between two band edges still lands
/// in exactly one of them.
fn analyze(frame: &[f32; WINDOW]) -> [f32; BANDS] {
    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(WINDOW);
    let mut input: Vec<f32> =
        frame.iter().zip(hann()).map(|(sample, weight)| sample * weight).collect();
    let mut spectrum = r2c.make_output_vec();
    if r2c.process(&mut input, &mut spectrum).is_err() {
        return [0.0; BANDS];
    }
    let bin_hz = RATE as f64 / WINDOW as f64;
    let edge = |b: usize| LOW_HZ * (HIGH_HZ / LOW_HZ).powf(b as f64 / BANDS as f64);
    let mut out = [0.0f32; BANDS];
    for (band, slot) in out.iter_mut().enumerate() {
        let lo = ((edge(band) / bin_hz).floor() as usize).max(1);
        let hi = (((edge(band + 1) / bin_hz).ceil() as usize).min(spectrum.len() - 1)).max(lo + 1);
        let power: f32 =
            spectrum[lo..hi].iter().map(|bin| bin.norm_sqr()).sum::<f32>() / (hi - lo) as f32;
        // Hann halves the amplitude, so `WINDOW / 2` is full scale for one bin.
        let magnitude = power.sqrt() / (WINDOW as f32 / 2.0);
        let db = 20.0 * (f64::from(magnitude) + 1e-9).log10();
        *slot = ((db - SILENCE_DB) / (LOUD_DB - SILENCE_DB)).clamp(0.0, 1.0) as f32;
    }
    out
}

#[cfg(test)]
fn band_hz(band: usize) -> f64 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf(band as f64 / (BANDS - 1) as f64)
}

fn hann() -> &'static [f32; WINDOW] {
    static WINDOW_GAIN: std::sync::OnceLock<[f32; WINDOW]> = std::sync::OnceLock::new();
    WINDOW_GAIN.get_or_init(|| {
        std::array::from_fn(|i| {
            (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / WINDOW as f64).cos()) as f32
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64) -> [f32; WINDOW] {
        std::array::from_fn(|i| {
            (0.5 * (std::f64::consts::TAU * hz * i as f64 / RATE as f64).sin()) as f32
        })
    }

    #[test]
    fn bands_follow_the_played_frequency() {
        for hz in [110.0, 440.0, 2000.0, 6000.0] {
            let bands = analyze(&tone(hz));
            let peak =
                bands.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap();
            let at = band_hz(peak);
            assert!((at / hz).ln().abs() < 0.35, "{hz} Hz peaked at band {peak} ({at} Hz)");
            assert!(bands[peak] > 0.6, "{hz} Hz peak is too quiet: {}", bands[peak]);
        }
    }

    #[test]
    fn silence_is_flat() {
        assert!(analyze(&[0.0; WINDOW]).iter().all(|b| *b == 0.0));
    }
}
