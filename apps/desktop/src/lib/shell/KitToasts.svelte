<script lang="ts">
	/**
	 * Draws the kit's toast queue (`toast.success(…)` and friends, 94 call sites) as corner cards instead of the
	 * kit's own `Toaster`, which stacks itself and knows nothing about the other cards. The kit keeps the queue,
	 * dedupe and timers; the corner decides where each one goes. Errors and warnings are `alert` cards: they outrank
	 * plain toasts and are announced at once.
	 */
	import { Button, toast, type ToastItem } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import CornerNotice from "./CornerNotice.svelte";
	import * as notice from "./notice.svelte.ts";

	const TONE = {
		error: "error",
		warning: "warning",
		success: "success",
		info: "info",
		default: "neutral",
	} as const;

	/** How long "it is back" stays. */
	const ANSWER_MS = 2200;

	/** Its time stays stopped while an Undo is under way: the card leaves with the answer, not before. */
	let busy: Record<string, boolean> = $state({});

	async function run(t: ToastItem) {
		const action = t.action!;
		if (!("done" in action)) return (action.onClick(), toast.remove(t.id));
		busy[t.id] = true;
		toast.pause(t.id);
		try {
			if ((await (action as notice.UndoAction).onClick()) === false) toast.remove(t.id);
			else {
				toast.success((action as notice.UndoAction).done, { id: t.id, duration: ANSWER_MS });
				// The press stopped the clock. Under the pointer it stays stopped until the pointer leaves.
				if (!document.querySelector(`[data-corner-card="toast:${t.id}"]`)?.matches(":hover"))
					toast.resume(t.id);
			}
		} catch (e) {
			toast.remove(t.id);
			toast.error(errText(e));
		} finally {
			delete busy[t.id];
		}
	}

	// A card that left takes its mark and its clock with it.
	let had: string[] = [];
	$effect(() => {
		const now = toast.items.map((t) => t.id);
		for (const id of had) if (!now.includes(id)) notice.forget(id);
		had = now;
	});
</script>

{#each toast.items as t (t.id)}
	{@const key = `${t.count}\n${t.variant}\n${t.message}\n${t.description}`}
	{#snippet act()}
		{#if t.action}<Button size="sm" variant="glass" disabled={busy[t.id]} onclick={() => void run(t)}>
				{t.action.label}
			</Button>{/if}
	{/snippet}
	<CornerNotice
		id="toast:{t.id}"
		kind={t.variant === "error" || t.variant === "warning" ? "alert" : "toast"}
		tone={TONE[t.variant]}
		title={t.message}
		body={t.description}
		mark={notice.marks.get(t.id)}
		count={t.count}
		rev={key}
		life={t.action && !t.sticky ? { total: t.duration, gone: () => notice.elapsed(t.id, key) } : undefined}
		actions={t.action ? act : undefined}
		ondismiss={() => toast.remove(t.id)}
		onpause={() => (toast.pause(t.id), notice.hold(t.id))}
		onresume={() => {
			if (!busy[t.id]) (toast.resume(t.id), notice.release(t.id));
		}}
	/>
{/each}
