<script lang="ts">
	/**
	 * CaptureGallery — the screenshots a crewmate took for a task, as thumbnails (fetched when they scroll into view)
	 * that open full size. The bytes come from `crewmate_attachment`, the command that already serves a task's images
	 * to the apps: it reads only what the task recorded, so nothing else of the server's disk is reachable from here.
	 */
	import { hostCall } from "#lib/host.ts";
	import { cachedAttachment } from "#lib/crew/attachmentCache.ts";
	import type { TaskReview } from "#lib/crew.ts";
	import CaptureThumb from "./CaptureThumb.svelte";
	import CaptureViewer from "./CaptureViewer.svelte";
	import { captureParts, engineName } from "./taskReview.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		captures: NonNullable<TaskReview["captures"]>;
		taskId: string;
		crewmateId: string;
		hostKey: string;
	}

	let { captures, taskId, crewmateId, hostKey }: Props = $props();

	let opened = $state<number | null>(null);

	function labelOf(name: string): string {
		const p = captureParts(name);
		return p
			? m.crew_chat_capture_label({
					browser: engineName(p.engine),
					width: p.width,
					theme: p.theme === "dark" ? m.crew_chat_capture_theme_dark() : m.crew_chat_capture_theme_light(),
				})
			: name;
	}

	const items = $derived(
		captures.map((c) => ({
			name: c.name,
			label: labelOf(c.name),
			load: () =>
				cachedAttachment(
					`${hostKey}\n${crewmateId}\n${taskId}\n${c.name}`,
					() => ({ id: crewmateId, task: taskId, name: c.name, ...(hostKey ? { host: hostKey } : {}) }),
					(cmd, args) => hostCall(cmd, args),
				),
		})),
	);
</script>

<ul class="gallery" aria-label={m.crew_chat_capture_group()}>
	{#each items as it, i (it.name)}
		<CaptureThumb
			name={it.name}
			label={it.label}
			{taskId}
			{crewmateId}
			{hostKey}
			onopen={() => (opened = i)}
		/>
	{/each}
</ul>

{#if opened !== null && items[opened]}
	<CaptureViewer {items} index={opened} onindex={(i) => (opened = i)} onclose={() => (opened = null)} />
{/if}

<style>
	.gallery {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		list-style: none;
		margin: 6px 0 2px;
		padding: 0;
	}
</style>
