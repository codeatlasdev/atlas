<script lang="ts">
	/** Who is using the computer: a sentence first, then the owners, with Stop only on what Atlas started (#1463). */
	import { Button, toast } from "@codeatlasdev/ui";
	import { CircleCheck, TriangleAlert } from "@lucide/svelte";
	import { api, errText } from "#lib/api.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { bytes } from "./machine.ts";
	import { machine } from "./machine.svelte.ts";
	import type { OwnerUse } from "./pressure.ts";

	const SHOWN = 6;

	let why = $derived(machine.why);
	let owners = $derived(why?.owners.slice(0, SHOWN) ?? []);
	let sentence = $derived(
		why?.short === "memory"
			? m.panel_pressure_short_memory()
			: why?.short === "load"
				? m.panel_pressure_overloaded()
				: m.panel_pressure_fine(),
	);

	/** A terminal is stopped by closing its tab, so one without a tab here has no Stop. */
	const tabOf = (o: OwnerUse) =>
		o.stop?.kind === "terminal"
			? ws.doc.tabs.find((t) => t.pty === (o.stop as { pty: string }).pty)
			: undefined;
	const stoppable = (o: OwnerUse) => o.stop?.kind === "service" || !!tabOf(o);

	async function stop(o: OwnerUse) {
		const target = o.stop;
		if (!target) return;
		const ok = await confirmDialog(m.panel_pressure_stop_title({ name: o.name }), {
			description:
				target.kind === "service" ? m.panel_pressure_stop_service() : m.panel_pressure_stop_terminal(),
			confirmLabel: m.panel_pressure_stop(),
			destructive: true,
		});
		if (!ok) return;
		try {
			const tab = tabOf(o);
			if (target.kind === "service") await api.service(target.project_id, "stop_service", target.service);
			else if (tab) ws.closeTab(tab.id, true, true);
			await machine.refreshWhy();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

<section aria-label={m.panel_pressure_title()}>
	<h3 class="gl">{m.panel_pressure_title()}</h3>
	{#if !why}
		<p class="say" role={machine.whyFailed ? "alert" : "status"}>
			{machine.whyFailed ? m.panel_pressure_error() : m.panel_pressure_loading()}
		</p>
	{:else if !why.known && !why.owners.length}
		<p class="say" role="status">{m.panel_pressure_no_data()}</p>
	{:else}
		<p class="say" class:short={why.short} role="status">
			{#if why.short}<TriangleAlert size={14} aria-hidden="true" />{:else}<CircleCheck
					size={14}
					aria-hidden="true"
				/>{/if}
			<span>
				{sentence}
				{#if why.short && owners[0]}
					{m.panel_pressure_top({ name: owners[0].name, mem: bytes(owners[0].mem) })}
				{/if}
			</span>
		</p>
		<ul>
			{#each owners as o, i (i)}
				<li>
					<span class="name">{o.name}</span>
					<span class="of">
						{[
							o.project,
							o.outside ? m.panel_pressure_outside() : null,
							o.suspected ? m.panel_pressure_suspected() : null,
						]
							.filter(Boolean)
							.join(" · ")}
					</span>
					<span class="mem mono">{bytes(o.mem)}</span>
					{#if stoppable(o)}
						<Button
							size="sm"
							variant="ghost"
							aria-label={m.panel_pressure_stop_label({ name: o.name })}
							onclick={() => void stop(o)}
						>
							{m.panel_pressure_stop()}
						</Button>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</section>

<style>
	.gl {
		margin: 0;
		padding: 8px 6px 3px;
		font-size: 10.5px;
		font-weight: 650;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--ca-text-secondary);
	}
	.say {
		display: flex;
		align-items: flex-start;
		gap: 6px;
		margin: 0;
		padding: 2px 6px 6px;
		font-size: 12.5px;
	}
	/* On the first line, however many the sentence takes. */
	.say > :global(svg) {
		flex: none;
		margin-top: calc((1lh - 14px) / 2);
	}
	.short {
		color: var(--ca-semantic-error);
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 8px;
		min-height: 28px;
		padding: 0 6px;
		font-size: 12.5px;
	}
	.name,
	.of {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.of {
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
	.mem {
		margin-left: auto;
		flex: none;
		font-size: 11px;
		color: var(--ca-text-secondary);
	}
</style>
