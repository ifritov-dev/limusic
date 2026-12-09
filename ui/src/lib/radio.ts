// Home's liked-music radio: the parts worth testing on their own. Pure and rune-free, like
// `personal.ts`: `radio.check.ts` runs it under plain node.
import type { SongItem } from './api';

/**
 * What the card passes as the radio's `name`. Rust titles a radio queue `<name> Radio`, so the
 * fixed pair below is also how the card knows the queue playing right now is its own wave.
 * English like the other built queue titles ("Your songs", "Your uploads").
 */
export const RADIO_NAME = 'Your';
export const RADIO_QUEUE_TITLE = `${RADIO_NAME} Radio`;

export function isRadioWave(sourceName: string | null | undefined): boolean {
	return sourceName === RADIO_QUEUE_TITLE;
}

/** A shuffled index order, so each call can start the wave on a different liked song. */
function shuffled<T>(list: T[], random: () => number): T[] {
	const out = list.slice();
	for (let i = out.length - 1; i > 0; i--) {
		const j = Math.floor(random() * (i + 1));
		[out[i], out[j]] = [out[j], out[i]];
	}
	return out;
}

/**
 * Video ids to try seeding the radio with, in order: distinct, and only rows a radio can be asked
 * for. Callers walk them until one takes, because YouTube can answer "no radio" for a single
 * track and a wave that quietly does nothing is worse than one seeded a song later.
 */
export function seedsFrom(
	songs: SongItem[],
	limit = 3,
	random = Math.random,
	/** Ids a new wave should avoid: the track already playing, and the last seed used. */
	exclude: Iterable<string> = []
): string[] {
	const seen = new Set<string>(exclude);
	const seeds: string[] = [];
	for (const song of shuffled(songs, random)) {
		if (seeds.length >= limit) break;
		if (!song.video_id || seen.has(song.video_id)) continue;
		seen.add(song.video_id);
		seeds.push(song.video_id);
	}
	return seeds;
}

/** Distinct covers for the card's mosaic: the same album twice would draw one sleeve twice. */
export function coversFrom(songs: SongItem[], limit = 4): string[] {
	const seen = new Set<string>();
	const covers: string[] = [];
	for (const song of songs) {
		if (covers.length >= limit) break;
		if (!song.thumbnail || seen.has(song.thumbnail)) continue;
		seen.add(song.thumbnail);
		covers.push(song.thumbnail);
	}
	return covers;
}

/**
 * dBFS to 0..1 for the wave bars: -40 (near silence) to -4 (a loud master). Wide on purpose,
 * because dB is logarithmic and the top of the range is where every track already lives.
 */
export function levelToUnit(db: number | null | undefined): number {
	if (db == null || !Number.isFinite(db)) return 0;
	return Math.min(1, Math.max(0, (db + 40) / 36));
}

/**
 * What a bar should aim for: the absolute loudness, plus how far this window sits above the slow
 * baseline. Without the second term every bar just breathes with the mix; with it, a kick or a
 * snare reads as a hit even though the absolute level barely moves.
 */
export function waveDrive(unit: number, baseline: number): number {
	return Math.min(1, Math.max(0.02, 0.12 + unit * 0.88 + (unit - baseline) * 3.6));
}

/** Meter smoothing: move `attack` of the way up, `release` of the way down, per sample. */
export function followLevel(prev: number, next: number, attack: number, release: number): number {
	return prev + (next - prev) * (next > prev ? attack : release);
}

/**
 * How strongly bar `index` of `count` is lit. The row is the band the song is playing, not the
 * whole audible range: that band is mapped across the full width so the wave always fills its
 * space, and the real skewness decides whether its energy leans left or right.
 */
export function spectralShape(
	index: number,
	count: number,
	centroid: number,
	spread: number,
	skewness = 0
): number {
	if (count < 2 || !(centroid > 0) || !Number.isFinite(centroid)) return 0.5;
	const relative = Math.min(2, Math.max(0.45, spread / centroid));
	const lean = Math.min(2, Math.max(-2, Number.isFinite(skewness) ? skewness : 0));
	const mu = 0.5 - lean * 0.12;
	// Wide enough to reach both ends of the row: an empty edge would read as a broken meter.
	const sigma = Math.min(0.55, Math.max(0.42, 0.4 + relative * 0.08));
	const z = (index / (count - 1) - mu) / sigma;
	return Math.exp(-0.5 * z * z);
}
