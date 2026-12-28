<script lang="ts">
	/** Non-blocking toasts for errors outside any boundary, plus the dialog "Details" opens. */
	import { Button, Dialog } from "@codeatlasdev/ui";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import Lazy from "#lib/components/Lazy.svelte";
	import { errors } from "./errors.svelte.ts";
	import { headline } from "./report.ts";
	import { m } from "#lib/i18n/m.ts";

	/** Longer than the stock toast (4 s): there is something to read and act on. */
	const LIFETIME_MS = 12_000;

	/** Cards under the pointer, holding focus or behind a dialog: their time does not run. */
	let held = $state<Record<number, boolean>>({});
	/** One timer per card, so another card arriving does not restart it. */
	const timers = new Map<number, { repeats: number; timer: number; until: number }>();
	const stop = (id: number) => (clearTimeout(timers.get(id)?.timer), timers.delete(id));
	/** The time a held card had left. */
	const left = new Map<number, { repeats: number; ms: number }>();

	$effect(() => {
		const live = new Set<number>();
		for (const t of errors.toasts) {
			live.add(t.id);
			if (held[t.id]) {
				const running = timers.get(t.id);
				if (running) left.set(t.id, { repeats: running.repeats, ms: running.until - Date.now() });
				stop(t.id);
			}
			// The same error firing again starts its card's time over, so a live problem stays visible.
			else if (timers.get(t.id)?.repeats !== t.repeats) {
				stop(t.id);
				const was = left.get(t.id);
				left.delete(t.id);
				const ms = was?.repeats === t.repeats ? was.ms : LIFETIME_MS;
				const timer = window.setTimeout(() => errors.dismiss(t.id), ms);
				timers.set(t.id, { repeats: t.repeats, timer, until: Date.now() + ms });
			}
		}
		for (const id of timers.keys()) if (!live.has(id)) stop(id);
		for (const id of left.keys()) if (!live.has(id)) left.delete(id);
	});
	$effect(() => () => [...timers.keys()].forEach(stop));
</script>

{#each errors.toasts as t (t.id)}
	{#snippet act()}
		{#if t.host}
			<Button size="sm" variant="glass" onclick={() => errors.showHost(t)}>
				{m.errors_crash_card_report()}
			</Button>
			<Button size="sm" onclick={() => errors.restartHost(t.id)}>{m.errors_toasts_restart_host()}</Button>
		{:else}
			<Button size="sm" variant="glass" onclick={() => errors.show(t.report, t.id)}>
				{m.common_details()}
			</Button>
		{/if}
	{/snippet}
	<CornerNotice
		id="error:{t.id}"
		kind="alert"
		tone="error"
		title={headline(t.report).title}
		body={t.host ? m.errors_toasts_host_help() : t.report.message}
		count={t.repeats + 1}
		actions={act}
		pair={!!t.host}
		ondismiss={() => errors.dismiss(t.id)}
		onpause={() => (held[t.id] = true)}
		onresume={() => (held[t.id] = false)}
	/>
{/each}

<Dialog
	open={!!errors.current}
	onOpenChange={(o) => !o && (errors.current = null)}
	title={m.errors_toasts_dialog_title()}
	size="md"
>
	{#if errors.current}
		<Lazy
			load={() => import("./ErrorPanel.svelte")}
			props={{
				report: errors.current,
				variant: "dialog" as const,
				title: headline(errors.current).title,
				hint: headline(errors.current).hint,
				close: () => (errors.current = null),
				closeLabel: m.common_action_close(),
			}}
		/>
	{/if}
</Dialog>
