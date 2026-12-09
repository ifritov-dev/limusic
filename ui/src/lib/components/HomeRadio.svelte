<script lang="ts">
	// Home's Your Wave: one button that opens a YouTube radio seeded on a song from Liked Music,
	// with the covers of what it draws on filling the right of the band. The wave is endless and
	// deduped backend-side (`start_radio` drops a repeated first page, autoplay drops repeats
	// against the queue), so one wave does not play a song twice.
	//
	// The section asks for nothing it can't do: signed out or a library with no liked songs draws
	// nothing, rather than a play button that fails on click.
	import { onDestroy } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PauseIcon, PlayIcon, ReloadIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import * as api from '$lib/api';
	import type { SongItem } from '$lib/api';
	import { getCached, putCached, LIBRARY_SONGS_KEY } from '$lib/pagecache';
	import { thumb } from '$lib/thumb';
	import { auth, openPlayer, playback, toast } from '$lib/player.svelte';
	import {
		RADIO_NAME,
		coversFrom,
		followLevel,
		isRadioWave,
		levelToUnit,
		seedsFrom,
		spectralShape,
		waveDrive
	} from '$lib/radio';
	import { t } from '$lib/i18n.svelte';

	type Cached = { items: SongItem[]; continuation?: string };
	/** How many bands the Rust analyzer publishes (crates/player/src/analyzer.rs). */
	const BANDS = 32;

	// `$state.raw`: the whole liked library arrives here, and a deep proxy over thousands of rows
	// would tax every read for no benefit (same reason LibrarySongs uses it).
	let songs = $state.raw<SongItem[]>([]);
	let loading = $state(true);
	let busy = $state(false);
	/** The song the last wave opened on, so "new wave" doesn't hand back the same one. */
	let lastSeed: string | null = null;

	const covers = $derived(coversFrom(songs, 4));
	/** The queue playing right now is this card's wave: the backend names it `<name> Radio`. */
	const wave = $derived(isRadioWave(playback.queue.sourceName));
	const playing = $derived(wave && !!playback.now && !playback.paused);
	const disabled = $derived(busy || (!wave && (loading || !songs.length)));

	// A fixed, varied height profile. The audio supplies the level; this only decides how tall
	// each bar is at full loudness, so the row reads like a spectrum rather than one flat block.
	const BARS = Array.from({ length: 64 }, (_, i) => 24 + ((i * 37) % 68));

	/** Real output level of the audible deck, per bar, 0..1 and smoothed. */
	let levels = $state<number[]>(BARS.map(() => 0));
	/** Slow average of the real level, so beats stand out against it. */
	let baseline = 0;
	const barHeight = (level: number) => (playing ? 8 + level * 84 : 6);
	/** Bands the song is not actually playing are cut, not left as faint stubs. */
	const barOpacity = (level: number) => (playing ? Math.min(1, Math.max(0, (level - 0.15) * 5)) : 1);

	// Polls the audio tap only while this card's wave is what is playing, so ordinary listening
	// pays nothing. The command reads one mpv property; it never touches the audio itself.
	$effect(() => {
		if (!playing) {
			levels = levels.map(() => 0);
			baseline = 0;
			return;
		}
		let cancelled = false;
		const poll = async () => {
			const heard = await api.getAudioSpectrum().catch(() => null);
			if (cancelled || !heard) return;
			const unit = levelToUnit(heard.level);
			baseline += (unit - baseline) * 0.06;
			const drive = waveDrive(unit, baseline);
			const live = heard.bands?.length === BANDS && heard.bands.some((b) => b > 0.01);
			const peak = live ? Math.max(0.2, ...heard.bands) : 1;
			levels = levels.map((value, i) => {
				// FFT bands are the real thing; the moments below only cover the analyzer's short
				// warm-up after a track change.
				let target: number;
				if (live) {
					const at = (i / (levels.length - 1)) * (heard.bands.length - 1);
					const low = Math.floor(at);
					const high = Math.min(heard.bands.length - 1, low + 1);
					const band = heard.bands[low] * (1 - (at - low)) + heard.bands[high] * (at - low);
					// Against the loudest band of this instant, then curved up: the row shows the
					// shape of the spectrum, not 32 values that all sit near the top.
					const relative = band / peak;
					target = Math.min(1, Math.pow(relative, 1.5) * (0.55 + drive * 0.45));
				} else {
					const shape =
						0.15 + 0.85 * spectralShape(i, levels.length, heard.centroid, heard.spread, heard.skewness);
					const profile = 0.62 + BARS[i] / 240;
					target = Math.min(1, Math.pow(drive, 0.65) * shape * profile);
				}
				const attack = 0.55 + ((i * 17) % 40) / 100;
				const release = 0.06 + ((i * 29) % 12) / 100;
				return followLevel(value, target, attack, release);
			});
		};
		poll();
		const timer = setInterval(poll, 60);
		return () => {
			cancelled = true;
			clearInterval(timer);
		};
	});

	// A rewritten thumbnail size Google's CDN doesn't serve 404s: the wash degrades to the gradient
	// rather than a broken-image glyph (same guard as HomeHero). Re-armed when the covers change.
	let artFailed = $state(false);
	$effect(() => {
		covers[0];
		artFailed = false;
	});

	// The page is remounted on sign-in/out (the layout keys it on `auth.epoch`), so the fetch only
	// has to wait for the first account answer; `asked` keeps a late answer from fetching twice.
	let asked = false;
	let alive = true;
	onDestroy(() => (alive = false));
	$effect(() => {
		if (asked || !auth.account?.signedIn) return;
		asked = true;
		load();
	});

	async function load() {
		// Shared with Library ▸ Songs, which makes the same call: whichever surface opened first
		// warms the other, and a like/unlike drops the key for both.
		const cached = getCached<Cached>(LIBRARY_SONGS_KEY);
		if (cached) {
			songs = cached.items;
			loading = false;
			return;
		}
		try {
			const page = await api.getPlaylist(api.LIBRARY_SONGS_ID);
			if (!alive) return;
			songs = page.items;
			putCached(LIBRARY_SONGS_KEY, { items: page.items, continuation: page.continuation });
		} catch {
			// A missing section is the whole failure: home itself loaded, and a retry lives in the
			// Library. Drawing a dead play button here would be worse than drawing nothing.
		} finally {
			if (alive) loading = false;
		}
	}

	function press() {
		if (wave) {
			// Resumes a paused wave, pauses a playing one, and never restarts the queue.
			api.togglePause().catch((e) => toast.error(String(e)));
			return;
		}
		start();
	}

	/** Restart with different songs: a seed other than what is playing, and other than last time. */
	function restart() {
		start(true);
	}

	async function start(fresh = false) {
		if (busy) return;
		const avoid = new Set<string>();
		if (fresh || wave) {
			if (playback.now?.videoId) avoid.add(playback.now.videoId);
			if (lastSeed) avoid.add(lastSeed);
		}
		// A one-song library has nothing to avoid: better to replay it than to do nothing.
		let seeds = seedsFrom(songs, 3, Math.random, avoid);
		if (!seeds.length) seeds = seedsFrom(songs, 3);
		if (!seeds.length) return;
		busy = true;
		toast(t('toasts.starting_radio'));
		openPlayer();
		try {
			for (let i = 0; i < seeds.length; i++) {
				try {
					await api.startRadio('song', seeds[i], RADIO_NAME);
					lastSeed = seeds[i];
					return;
				} catch (e) {
					// One track without a radio shouldn't sink the wave: try the next liked song,
					// and only say something once every seed has failed.
					if (i === seeds.length - 1) toast.error(String(e));
				}
			}
		} finally {
			busy = false;
		}
	}
</script>

{#if auth.account?.signedIn && (loading || songs.length)}
	<section class="relative overflow-hidden rounded-2xl border">
		<!-- The wash and its fade share one layer (`art-wash` on the wrapper): see HomeHero. -->
		<div class="art-wash pointer-events-none absolute inset-0 overflow-hidden">
			{#if covers[0] && !artFailed}
				<!-- 96px: blur-2xl throws away every detail bigger than a few pixels anyway (HomeHero). -->
				<img
					src={thumb(covers[0], 96)}
					alt=""
					class="absolute inset-0 h-full w-full scale-110 object-cover opacity-60 blur-2xl"
					onerror={() => (artFailed = true)}
				/>
			{/if}
			<div class="absolute inset-0 bg-gradient-to-r from-background via-background/80 to-background/40"></div>
		</div>
		<div class="relative flex items-center gap-6 p-4 sm:p-5">
			<div class="min-w-0 shrink-0">
				<h2 class="font-heading text-2xl font-bold tracking-tight">{t('home.your_wave')}</h2>
				<p class="mt-0.5 max-w-[22rem] text-sm text-muted-foreground">
					{t('home.your_wave_tagline')}
				</p>
				<div class="mt-3 flex items-center gap-2">
					<Button class="gap-2 rounded-full" {disabled} onclick={press}>
						<!-- HugeiconsIcon freezes `icon` at mount and only re-renders `showAlt`, so the
						     play/pause swap has to ride `altIcon` (same as PlayerBar). -->
						<HugeiconsIcon icon={PauseIcon} altIcon={PlayIcon} showAlt={!playing} class="h-4 w-4" />
						{playing ? t('player.pause') : t('player.play')}
					</Button>
					<Button
						variant="outline"
						size="icon"
						class="rounded-full"
						title={t('home.new_wave')}
						aria-label={t('home.new_wave')}
						{disabled}
						onclick={restart}
					>
						<HugeiconsIcon icon={ReloadIcon} class="h-4 w-4" />
					</Button>
				</div>
			</div>
			<!-- The middle is otherwise dead space between the text and the covers. Idle, it is a row
			     of dots; playing, the same bars follow the real output level, so the change reads as
			     a state and the motion as the song. -->
			<div
				class="hidden h-16 min-w-0 flex-1 items-center justify-center overflow-hidden md:flex"
				aria-hidden="true"
			>
				<div class="wave-fade flex h-full w-full items-center justify-between">
					{#each BARS as _, i (i)}
						<!-- Percentages on both ends of the transition (and a floor while playing), so
						     pause and resume interpolate instead of snapping, and silence still shows
						     a bar rather than a gap. -->
						<span
							class="wave-bar w-[5px] shrink-0 rounded-full {playing
								? 'bg-primary/60'
								: 'bg-foreground/15'}"
							style="height:{barHeight(levels[i])}%;opacity:{barOpacity(levels[i])};"
						></span>
					{/each}
				</div>
			</div>
			<!-- Four sleeves, so the band has a face and the space beside the text isn't a void.
			     Hidden on narrow windows, where the text needs the width more than the mosaic does. -->
			<div class="ml-auto hidden shrink-0 sm:block">
				{#if loading}
					<div
						class="grid h-28 w-28 grid-cols-2 grid-rows-2 gap-0.5 overflow-hidden rounded-xl"
						aria-hidden="true"
					>
						{#each Array(4) as _, i (i)}
							<Skeleton class="h-full w-full rounded-none" />
						{/each}
					</div>
				{:else if covers.length >= 4}
					<div class="grid h-28 w-28 grid-cols-2 grid-rows-2 overflow-hidden rounded-xl shadow-lg">
						{#each covers as cover (cover)}
							<img src={thumb(cover, 400)} alt="" class="h-full w-full object-cover" />
						{/each}
					</div>
				{:else if covers.length}
					<div class="flex gap-1.5">
						{#each covers as cover (cover)}
							<img
								src={thumb(cover, 400)}
								alt=""
								class="h-28 w-28 rounded-xl object-cover shadow-lg"
							/>
						{/each}
					</div>
				{/if}
			</div>
		</div>
	</section>
{/if}

<style>
	/* 120 ms: a touch longer than the 60 ms sample gap, so 16 Hz updates read as motion. */
	.wave-bar {
		transition:
			height 120ms linear,
			opacity 160ms ease,
			background-color 300ms ease;
	}

	/* Fades the ends into the band instead of starting and stopping on a hard edge. */
	.wave-fade {
		mask-image: linear-gradient(to right, transparent, black 8%, black 92%, transparent);
		-webkit-mask-image: linear-gradient(
			to right,
			transparent,
			black 8%,
			black 92%,
			transparent
		);
	}

	@media (prefers-reduced-motion: reduce) {
		.wave-bar {
			transition: none;
		}
	}
</style>
