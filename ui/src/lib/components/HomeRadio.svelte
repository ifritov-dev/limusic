<script lang="ts">
	// Home's Radio: one button that opens a YouTube radio seeded on a song from Liked Music, with
	// the covers of what it draws on filling the right of the band. The wave is endless and deduped
	// backend-side (`start_radio` drops a repeated first page, autoplay drops repeats against the
	// queue), so one wave does not play a song twice.
	//
	// The section asks for nothing it can't do: signed out or a library with no liked songs draws
	// nothing, rather than a play button that fails on click.
	import { onDestroy } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PauseIcon, PlayIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import * as api from '$lib/api';
	import type { SongItem } from '$lib/api';
	import { getCached, putCached, LIBRARY_SONGS_KEY } from '$lib/pagecache';
	import { thumb } from '$lib/thumb';
	import { auth, openPlayer, playback, toast } from '$lib/player.svelte';
	import { RADIO_NAME, coversFrom, isRadioWave, seedsFrom } from '$lib/radio';
	import { t } from '$lib/i18n.svelte';

	type Cached = { items: SongItem[]; continuation?: string };

	// `$state.raw`: the whole liked library arrives here, and a deep proxy over thousands of rows
	// would tax every read for no benefit (same reason LibrarySongs uses it).
	let songs = $state.raw<SongItem[]>([]);
	let loading = $state(true);
	let busy = $state(false);

	const covers = $derived(coversFrom(songs, 4));
	/** The queue playing right now is this card's wave: the backend names it `<name> Radio`. */
	const wave = $derived(isRadioWave(playback.queue.sourceName));
	const playing = $derived(wave && !!playback.now && !playback.paused);
	const disabled = $derived(busy || (!wave && (loading || !songs.length)));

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

	async function start() {
		if (busy) return;
		const seeds = seedsFrom(songs);
		if (!seeds.length) return;
		busy = true;
		toast(t('toasts.starting_radio'));
		openPlayer();
		try {
			for (let i = 0; i < seeds.length; i++) {
				try {
					await api.startRadio('song', seeds[i], RADIO_NAME);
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
		<div class="relative flex items-center gap-5 p-4 sm:p-5">
			<div class="min-w-0 flex-1">
				<h2 class="font-heading text-2xl font-bold tracking-tight">{t('common.radio')}</h2>
				<p class="mt-0.5 text-sm text-muted-foreground">{t('home.radio_tagline')}</p>
				<Button class="mt-3 gap-2 rounded-full" disabled={disabled} onclick={press}>
					<HugeiconsIcon icon={playing ? PauseIcon : PlayIcon} class="h-4 w-4" />
					{playing ? t('player.pause') : t('player.play')}
				</Button>
			</div>
			<!-- Four sleeves, so the band has a face and the space beside the text isn't a void.
			     Hidden on narrow windows, where the text needs the width more than the mosaic does. -->
			<div class="hidden shrink-0 sm:block">
				{#if loading}
					<div class="grid h-28 w-28 grid-cols-2 grid-rows-2 gap-0.5 overflow-hidden rounded-xl" aria-hidden="true">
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
