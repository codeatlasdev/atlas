<script lang="ts">
	/**
	 * CaptureThumb — one capture as a small button in the review card. Its image is fetched from the crew server only
	 * once it scrolls into view (a task can carry sixteen full-page screenshots, and the thread keeps many tasks), and
	 * is cached by task and name, so the viewer reuses the same fetch. A fetch that fails says so on this one only.
	 */
	import { hostCall } from "#lib/host.ts";
	import { cachedAttachment } from "#lib/crew/attachmentCache.ts";
	import type { LoadedImage } from "#lib/crew/attachments.ts";
	import BlobImg from "./BlobImg.svelte";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		name: string;
		/** How a person calls it: "Chromium, 390 px, dark theme". */
		label: string;
		taskId: string;
		crewmateId: string;
		hostKey: string;
		onopen: () => void;
	}

	let { name, label, taskId, crewmateId, hostKey, onopen }: Props = $props();

	let item = $state<HTMLElement | undefined>();
	let visible = $state(false);
	$effect(() => {
		if (!item || visible) return;
		if (typeof IntersectionObserver === "undefined") {
			visible = true;
			return;
		}
		const seen = new IntersectionObserver((entries) => {
			if (entries.some((e) => e.isIntersecting)) {
				visible = true;
				seen.disconnect();
			}
		});
		seen.observe(item);
		return () => seen.disconnect();
	});

	const load = $derived<Promise<LoadedImage> | null>(
		visible
			? cachedAttachment(
					`${hostKey}\n${crewmateId}\n${taskId}\n${name}`,
					() => ({ id: crewmateId, task: taskId, name, ...(hostKey ? { host: hostKey } : {}) }),
					(cmd, args) => hostCall(cmd, args),
				)
			: null,
	);
</script>

<li class="capture" bind:this={item}>
	{#if load}
		{#await load}
			<span class="ph" role="img" aria-label={m.crew_chat_capture_loading({ label })}></span>
		{:then img}
			<button class="thumb" aria-label={m.crew_chat_capture_open({ label })} onclick={onopen}>
				<BlobImg bytes={img.bytes} mime={img.mime} alt={label} />
			</button>
		{:catch}
			<span class="ph failed" role="img" aria-label={m.crew_chat_capture_failed({ label })}>!</span>
		{/await}
	{:else}
		<span class="ph" role="img" aria-label={m.crew_chat_capture_loading({ label })}></span>
	{/if}
</li>

<style>
	.capture {
		display: block;
		padding: 0;
	}
	.ph,
	.thumb {
		display: flex;
		align-items: center;
		justify-content: center;
		width: 96px;
		height: 96px;
		border-radius: 10px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised, var(--ca-surface));
		padding: 0;
		overflow: hidden;
		cursor: default;
	}
	.ph {
		border-style: dashed;
		color: var(--ca-text-secondary);
	}
	/* A full-page screenshot is tall: its top is what says which page it is. */
	.thumb {
		object-fit: cover;
		object-position: top;
	}
	.thumb:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
</style>
