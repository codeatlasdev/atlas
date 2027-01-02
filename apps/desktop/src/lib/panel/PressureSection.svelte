<!--
  Is my computer fine, who is using it, what can I do (#1463, #1528): the verdict, memory as one whole, then who holds
  it, with Stop only on what Atlas started.
-->
<script lang="ts">
	import type { Snippet } from "svelte";
	import { Button, toast } from "@codeatlasdev/ui";
	import { CircleCheck, CircleHelp, Cpu, TriangleAlert } from "@lucide/svelte";
	import { api, errText } from "#lib/api.ts";
	import { agentStateLabel } from "#lib/agentState.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { bytes, serviceNote } from "./machine.ts";
	import { machine } from "./machine.svelte.ts";
	import MemoryBar from "./MemoryBar.svelte";
	import OwnerIcon from "./OwnerIcon.svelte";
	import { culprit, KIND_COLOR, kindLabel, memoryParts, ownerIcon, ownerName } from "./owners.ts";
	import type { OwnerUse } from "./pressure.ts";

	/** What goes between the memory bar and who holds it. */
	let { kept }: { kept?: Snippet } = $props();

	const SHOWN = 5;

	let all = $state(false);
	let why = $derived(machine.why);
	let report = $derived(machine.report);
	let owners = $derived(why?.owners ?? []);
	// A button that hides a single row is worth less than the row.
	let folded = $derived(owners.length > SHOWN + 1);
	let shown = $derived(all || !folded ? owners : owners.slice(0, SHOWN));
	let memory = $derived(
		memoryParts(owners, report?.mem_total_bytes ?? null, report?.mem_available_pct ?? null),
	);
	let top = $derived(why ? culprit(why) : null);
	let verdict = $derived(why?.short ?? (why?.busy ? "busy" : "fine"));
	let peak = $derived(Math.max(1, ...owners.map((o) => o.mem)));

	/** A terminal is stopped by closing its tab, so one without a tab here has no Stop. */
	const tabOf = (o: OwnerUse) =>
		o.stop?.kind === "terminal"
			? ws.doc.tabs.find((t) => t.pty === (o.stop as { pty: string }).pty)
			: undefined;
	const stoppable = (o: OwnerUse) => o.stop?.kind === "service" || !!tabOf(o);

	const headline = $derived(
		verdict === "memory"
			? m.panel_pressure_short_memory()
			: verdict === "load"
				? m.panel_pressure_overloaded()
				: verdict === "busy"
					? m.panel_pressure_busy()
					: m.panel_pressure_fine(),
	);

	/** The one thing to do about the heaviest owner while the computer is short. */
	function advice(o: OwnerUse): string {
		const name = ownerName(o);
		const what =
			verdict === "load"
				? m.panel_pressure_advice_load({ name })
				: m.panel_pressure_advice_memory({ name, mem: bytes(o.mem) });
		const todo = stoppable(o)
			? m.panel_pressure_do_stop()
			: o.outside && o.kind === "agent"
				? m.panel_pressure_do_agent()
				: m.panel_pressure_do_app();
		return `${what} ${todo}`;
	}

	/** Under the name: what it is and where, what an agent is doing, what is wrong with a service. */
	function about(o: OwnerUse): { text: string; warn: boolean } {
		const stop = o.stop;
		if (stop?.kind === "service") {
			const s = report?.services.find((s) => s.project_id === stop.project_id && s.name === stop.service);
			const note = s && serviceNote(s);
			if (note) return { text: note.text, warn: true };
		}
		const tab = tabOf(o);
		const state = tab?.agent ? agents.status[tab.id]?.state : undefined;
		if (o.kind === "atlas") return { text: m.panel_pressure_this_app(), warn: false };
		const parts = [
			kindLabel(o.kind),
			o.project && o.suspected ? m.panel_pressure_probably_in({ project: o.project }) : o.project,
			state ? agentStateLabel(state) : null,
			o.outside && o.kind === "agent" ? m.panel_pressure_outside() : null,
		];
		return { text: parts.filter(Boolean).join(" · "), warn: false };
	}

	async function stop(o: OwnerUse) {
		const target = o.stop;
		if (!target) return;
		// What stopping this terminal would end, by name. Stopping is now, with no Undo: it is asked for to free memory.
		const tab = tabOf(o);
		const { lossesOf, lossLine, lossDetails } = await import("#lib/shell/loses.ts");
		const losses = tab && target.kind !== "service" ? await lossesOf([tab]) : [];
		const ok = await confirmDialog(m.panel_pressure_stop_title({ name: ownerName(o) }), {
			description:
				target.kind === "service"
					? m.panel_pressure_stop_service()
					: [...losses.map(lossLine), ...lossDetails(losses), m.panel_pressure_stop_terminal()].join("\n"),
			confirmLabel: m.panel_pressure_stop(),
			destructive: true,
		});
		if (!ok) return;
		try {
			if (target.kind === "service") await api.service(target.project_id, "stop_service", target.service);
			else if (tab) ws.closeTab(tab.id, true, true);
			await machine.refreshWhy();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

{#snippet stopButton(o: OwnerUse, strong: boolean)}
	<Button
		size="sm"
		variant={strong ? "filled" : "ghost"}
		aria-label={m.panel_pressure_stop_label({ name: ownerName(o) })}
		onclick={() => void stop(o)}
	>
		{m.panel_pressure_stop()}
	</Button>
{/snippet}

<section aria-label={m.panel_pressure_title()}>
	{#if !why}
		<p class="quiet" role={machine.whyFailed ? "alert" : "status"}>
			{machine.whyFailed ? m.panel_pressure_error() : m.panel_pressure_loading()}
		</p>
	{:else if !why.known && !owners.length}
		<div class="verdict" data-state="unknown">
			<span class="sign" aria-hidden="true"><CircleHelp size={22} /></span>
			<div class="said" role="status"><p class="headline">{m.panel_pressure_no_data()}</p></div>
		</div>
	{:else}
		<div class="verdict" data-state={verdict}>
			<span class="sign" aria-hidden="true">
				{#if verdict === "memory"}<TriangleAlert
						size={22}
					/>{:else if verdict === "load" || verdict === "busy"}<Cpu size={22} />{:else}<CircleCheck
						size={22}
					/>{/if}
			</span>
			<div class="said" role="status">
				<p class="headline">{headline}</p>
				{#if top}<p class="advice">{advice(top)}</p>{/if}
			</div>
		</div>

		<MemoryBar {memory} short={verdict === "memory"} />

		{@render kept?.()}

		<div>
			<h3>{m.panel_pressure_title()}</h3>
			<ul>
				{#each shown as o, i (i)}
					{@const note = about(o)}
					<li>
						<OwnerIcon icon={ownerIcon(o)} agent={tabOf(o)?.agent ?? o.name} color={KIND_COLOR[o.kind]} />
						<div class="who">
							<div class="line">
								<span class="name">{ownerName(o)}</span>
								<span class="mem">{bytes(o.mem)}</span>
							</div>
							<div class="share">
								<span style:width="{(o.mem / peak) * 100}%" style:background={KIND_COLOR[o.kind]}></span>
							</div>
							<span class="about" class:warn={note.warn}>{note.text}</span>
						</div>
						<div class="act">
							{#if stoppable(o)}{@render stopButton(o, o === top)}{/if}
						</div>
					</li>
				{/each}
			</ul>
			{#if folded}
				<Button size="sm" variant="ghost" onclick={() => (all = !all)}>
					{all ? m.panel_pressure_fewer() : m.panel_pressure_more({ count: owners.length - SHOWN })}
				</Button>
			{/if}
		</div>
	{/if}
</section>

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: 18px;
		padding: 4px 6px;
	}
	.quiet {
		margin: 0;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.verdict {
		--tone: var(--ca-semantic-success);
		display: flex;
		gap: 12px;
		align-items: flex-start;
		padding: 14px;
		border-radius: 12px;
		background: color-mix(in oklab, var(--tone) 12%, transparent);
	}
	.verdict[data-state="unknown"] {
		--tone: var(--ca-text-secondary);
	}
	.verdict[data-state="busy"] {
		--tone: var(--ca-semantic-info);
	}
	.verdict[data-state="load"] {
		--tone: var(--ca-semantic-warning);
	}
	.verdict[data-state="memory"] {
		--tone: var(--ca-semantic-error);
	}
	/* As tall as the headline's first line, so the icon sits on it however much text follows. */
	.sign {
		display: grid;
		place-content: center;
		height: 20.8px;
		flex: none;
		color: var(--tone);
	}
	.said p {
		margin: 0;
	}
	.headline {
		font-size: 16px;
		font-weight: 650;
		line-height: 1.3;
		text-wrap: balance;
	}
	.said .advice {
		margin-top: 4px;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	h3 {
		margin: 0 0 6px;
		font-size: 13px;
		font-weight: 600;
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 6px 0;
	}
	.who {
		display: flex;
		flex: 1;
		min-width: 0;
		flex-direction: column;
		gap: 3px;
	}
	.line {
		display: flex;
		justify-content: space-between;
		gap: 8px;
		font-size: 13px;
	}
	.name,
	.about {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.name {
		min-width: 0;
		font-weight: 550;
	}
	.mem {
		flex: none;
		font-variant-numeric: tabular-nums;
	}
	.share {
		height: 4px;
		border-radius: 2px;
		background: var(--ca-surface-sunken);
	}
	.share span {
		display: block;
		height: 100%;
		border-radius: 2px;
	}
	.about {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.about.warn {
		color: var(--ca-semantic-warning);
	}
	/* Every row keeps the column, so the sizes line up whether or not there is a button. */
	.act {
		display: flex;
		flex: none;
		width: 64px;
		justify-content: flex-end;
	}
</style>
