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

	/** Cards under the pointer or holding focus: their time does not run. */
	let held = $state<Record<number, boolean>>({});
	/** One timer per card, so another card arriving does not restart it. */
	const timers = new Map<number, { repeats: number; timer: number }>();
	const stop = (id: number) => (clearTimeout(timers.get(id)?.timer), timers.delete(id));

	$effect(() => {
		const live = new Set<number>();
		for (const t of errors.toasts) {
			live.add(t.id);
			if (held[t.id]) stop(t.id);
			// The same error firing again starts its card's time over, so a live problem stays visible.
			else if (timers.get(t.id)?.repeats !== t.repeats) {
				stop(t.id);
				const timer = window.setTimeout(() => errors.dismiss(t.id), LIFETIME_MS);
				timers.set(t.id, { repeats: t.repeats, timer });
			}
		}
		for (const id of timers.keys()) if (!live.has(id)) stop(id);
	});
	$effect(() => () => [...timers.keys()].forEach(stop));
</script>

{#each errors.toasts as t (t.id)}
	{#snippet act()}
		{#if t.host}
			<Button size="sm" onclick={() => errors.restartHost(t.id)}>{m.errors_toasts_restart_host()}</Button>
			<Button size="sm" variant="glass" onclick={() => errors.showHost(t)}>
				{m.errors_crash_card_report()}
			</Button>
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
