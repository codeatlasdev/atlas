<!-- How big the crewmate's notes are against the cap, a warning above it, and the move of the oldest notes to the archive. -->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { formatBytes } from "#lib/viewers/kind.ts";
	import { m } from "#lib/i18n/m.ts";

	let { settings }: { settings: CrewmateSettings } = $props();

	const info = $derived(settings.memoryInfo);
	let archive = $state<string | null>(null);

	async function move() {
		try {
			const r = await settings.archiveMemory();
			if (r === "busy") toast.info(m.crew_settings_memory_archive_busy());
			else if (r === "small") toast.info(m.crew_settings_memory_archive_small());
			else {
				toast.success(m.crew_settings_memory_archive_done({ size: formatBytes(r.moved) }));
				archive = null;
			}
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function toggle(e: Event) {
		if (!(e.currentTarget as HTMLDetailsElement).open) return;
		try {
			archive = await crew.getMemoryArchive();
		} catch (err) {
			toast.error(errText(err));
		}
	}
</script>

{#if info}
	<div class="size" class:over={info.over}>
		<span class="figures">
			{m.crew_settings_memory_size({ size: formatBytes(info.bytes), cap: formatBytes(info.cap) })}
		</span>
		{#if info.over}
			<span class="warn" role="status">{m.crew_settings_memory_over()}</span>
		{/if}
		{#if info.over || info.bytes > (info.cap / 4) * 3}
			<Button size="sm" variant="ghost" loading={settings.memoryArchiving} onclick={() => void move()}>
				{m.crew_settings_memory_archive_button()}
			</Button>
		{/if}
	</div>
	{#if info.archive_bytes > 0}
		<details class="archive" ontoggle={(e) => void toggle(e)}>
			<summary>{m.crew_settings_memory_archive_summary({ size: formatBytes(info.archive_bytes) })}</summary>
			<textarea
				class="archive-text"
				readonly
				aria-label={m.crew_settings_memory_archive_summary({ size: formatBytes(info.archive_bytes) })}
				value={archive ?? ""}></textarea>
		</details>
	{/if}
{/if}

<style>
	.size {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.size.over .figures {
		color: var(--ca-warning, var(--ca-text-primary));
		font-weight: 600;
	}
	.warn {
		color: var(--ca-warning, var(--ca-text-primary));
	}
	.archive {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.archive summary {
		cursor: pointer;
	}
	.archive-text {
		width: 100%;
		min-height: 140px;
		margin-top: 6px;
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
		resize: vertical;
	}
</style>
