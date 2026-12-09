//! Push the analyzer's bands to the webview.
//!
//! The card used to poll a command on a timer. A webview that goes inactive throttles timers, so
//! the bars sat frozen until the window was touched again. Events ride the app's own channel and
//! do not depend on a page timer.
use std::time::Duration;

use player::Analyzer;
use tauri::{AppHandle, Emitter, State};

use crate::state::AppState;

/// The current bands, for a window that missed pushes while it was throttled in the background.
#[tauri::command]
pub fn get_wave_bands(state: State<'_, std::sync::Arc<AppState>>) -> Vec<f32> {
    state.analyzer.bands().to_vec()
}

pub fn spawn(app: AppHandle, analyzer: Analyzer) {
    tauri::async_runtime::spawn(async move {
        // NaN never compares equal, so the first frame always goes out.
        let mut last = [f32::NAN; player::SPECTRUM_BANDS];
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let bands = analyzer.bands();
            if bands != last {
                last = bands;
                let _ = app.emit("wave-bands", bands.to_vec());
            }
        }
    });
}
