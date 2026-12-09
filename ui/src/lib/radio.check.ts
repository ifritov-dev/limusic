// Self-check for home's radio helpers. Plain node, like the other checks here:
//
//     node --experimental-strip-types ui/src/lib/radio.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import {
	RADIO_NAME,
	RADIO_QUEUE_TITLE,
	coversFrom,
	followLevel,
	isRadioWave,
	levelToUnit,
	spectralShape,
	waveDrive,
	seedsFrom
} from './radio.ts';
import type { SongItem } from './api.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

const song = (id: string, thumbnail?: string): SongItem => ({
	video_id: id,
	title: id,
	artists: 'a',
	thumbnail
});

// The backend builds `<name> Radio`, and the card recognises its own queue by that exact title.
ok(RADIO_QUEUE_TITLE === `${RADIO_NAME} Radio`, 'the queue title is what Rust builds');
ok(isRadioWave('Your Radio'), 'the wave is recognised');
ok(!isRadioWave('Your Radio 2'), 'a lookalike title is not the wave');
ok(!isRadioWave('Some Song Radio'), 'another radio is not the wave');
ok(!isRadioWave(null), 'no queue is not the wave');

// Deterministic random: always the first candidate, so the shuffle itself is not under test.
const first = () => 0;
const songs = [song('a'), song('b'), song('a'), song('c'), song('')];
const seeds = seedsFrom(songs, 3, first);
ok(seeds.length === 3, 'three seeds');
ok(new Set(seeds).size === seeds.length, 'seeds are distinct');
ok(!seeds.includes(''), 'an empty id is never a seed');
ok(seedsFrom([], 3, first).length === 0, 'no likes, no seeds');
ok(seedsFrom([song('a'), song('a')], 3, first).join() === 'a', 'duplicates collapse');
ok(seedsFrom(songs, 0, first).length === 0, 'a zero limit asks for nothing');
ok(
	seedsFrom(songs, 3, first, ['a']).join() === 'b,c',
	'a new wave skips the seed already playing'
);
ok(seedsFrom([song('a'), song('b')], 3, first, ['a', 'b']).length === 0, 'everything avoided');

const ordered = [song('a'), song('b'), song('c')];
ok(
	seedsFrom(ordered, 3, () => 0.999).join() === 'a,b,c',
	'the picked order follows the shuffle'
);

const covers = coversFrom([song('a', 'x'), song('b', 'x'), song('c'), song('d', 'y'), song('e', 'z')]);
ok(covers.join() === 'x,y,z', 'covers are distinct, skip missing art, and stop at four');
ok(coversFrom([]).length === 0, 'no likes, no covers');

// The wave bars: real dBFS from the audio tap, clamped to the meter's range.
ok(levelToUnit(-40) === 0, 'the floor is silence');
ok(levelToUnit(-4) === 1, 'a loud master tops out');
ok(levelToUnit(-22) === 0.5, 'the middle of the range is half');
ok(levelToUnit(0) === 1 && levelToUnit(-90) === 0, 'clamped both ways');
ok(levelToUnit(null) === 0 && levelToUnit(Number.NEGATIVE_INFINITY) === 0, 'no reading rests');

// Attack faster than release, so hits land and tails do not flicker.
const up = followLevel(0, 1, 0.6, 0.12);
const down = followLevel(1, 0, 0.6, 0.12);
ok(up === 0.6 && down === 0.88, 'attack and release are taken as given');
ok(followLevel(0.4, 0.4, 0.6, 0.12) === 0.4, 'a steady reading holds');

// A hit above the baseline lifts the bars above their sustained height, and a dip below it
// drops them further than the absolute level alone would.
const steady = waveDrive(0.8, 0.8);
ok(waveDrive(0.95, 0.8) > steady, 'a hit above the baseline lifts');
ok(waveDrive(0.6, 0.8) < steady, 'a dip falls further');
ok(waveDrive(1, 1) <= 1 && waveDrive(0, 0) >= 0.02, 'the drive is bounded');

// The played band fills the row: no dead ends, and the real skewness decides which side leans.
ok(spectralShape(0, 64, 1000, 600) > 0.1, 'the left end is lit');
ok(spectralShape(63, 64, 1000, 600) > 0.1, 'the right end is lit');
ok(
	spectralShape(20, 64, 1000, 600, 1.6) > spectralShape(44, 64, 1000, 600, 1.6),
	'positive skew leans left'
);
ok(
	spectralShape(44, 64, 1000, 600, -1.6) > spectralShape(20, 64, 1000, 600, -1.6),
	'negative skew leans right'
);
ok(spectralShape(0, 64, Number.NaN, 100) === 0.5, 'no centroid, no lean');

console.log('ok');
