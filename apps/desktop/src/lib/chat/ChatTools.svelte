<!--
	What a person does with the answers from the keyboard and the pointer: find, copy the last answer, go to the previous
	or next message and quote what is selected. The keys work while the chat has the focus.
-->
<script lang="ts">
	import { tick, untrack } from "svelte";
	import { ChevronDown, ChevronUp, TextQuote, X } from "@lucide/svelte";
	import { toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { label, primaryKey, IS_MAC } from "#lib/keys.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { answerKeys } from "./answers.ts";
	import { answerCopy, writeClipboard } from "./copy.ts";
	import { findRows, quoted, rangesOf } from "./find.ts";
	import { createRows, type Row, type TurnData } from "./rows.ts";
	import type Transcript from "./Transcript.svelte";
	import type { ViewOptions } from "./view.ts";

	let {
		root,
		turns,
		options,
		transcript,
		onquote,
	}: {
		root: HTMLElement | undefined;
		turns: readonly TurnData[];
		options: ViewOptions;
		transcript: ReturnType<typeof Transcript> | undefined;
		/** Absent where nothing can be written. */
		onquote?: ((quote: string) => void) | undefined;
	} = $props();

	const rowsOf = createRows();
	let finding = $state(false);
	let query = $state("");
	let at = $state(0);
	let input = $state<HTMLInputElement>();
	const rows = $derived(finding ? rowsOf(turns, options) : []);
	const hits = $derived(findRows(rows, query));
	/** The newest first: where a person who just read the answer is looking. */
	const current = $derived(hits[hits.length - 1 - Math.min(at, hits.length - 1)]);

	async function show(key: string) {
		const selector = `[data-key="${CSS.escape(key)}"]`;
		let row = root?.querySelector(selector);
		// A row already drawn moves only as far as its match needs: nothing on screen jumps.
		if (row) transcript?.hold();
		else {
			transcript?.reveal(key);
			await tick();
			row = root?.querySelector(selector);
		}
		if (!row) return;
		const ranges = rangesOf(row, query);
		if (typeof Highlight !== "undefined") CSS.highlights.set("chat-find", new Highlight(...ranges));
		ranges[0]?.startContainer.parentElement?.scrollIntoView({ block: "nearest" });
	}
	$effect(() => {
		void query;
		const key = finding ? current : undefined;
		if (key) untrack(() => void show(key));
		else clear();
	});
	const clear = () => typeof Highlight !== "undefined" && CSS.highlights.delete("chat-find");
	$effect(() => clear);

	const move = (older: number) => hits.length && (at = (at + older + hits.length) % hits.length);
	/** The words stay for the next time, selected. */
	function close() {
		finding = false;
		clear();
		root?.querySelector("textarea")?.focus();
	}

	let picked = $state<{ text: string; x: number; y: number }>();
	function selected() {
		const selection = getSelection();
		const text = selection?.toString().trim();
		const node = selection?.anchorNode;
		const inside =
			node && (node instanceof Element ? node : node.parentElement)?.closest(".md-result, .bubble");
		if (!onquote || !text || !inside || !root?.contains(inside)) return (picked = undefined);
		const rect = [...selection!.getRangeAt(0).getClientRects()].at(-1);
		if (!rect) return (picked = undefined);
		const box = root.getBoundingClientRect();
		picked = {
			text,
			x: Math.max(4, Math.min(rect.right - box.left, box.width - 110)),
			y: Math.max(4, Math.min(rect.bottom - box.top + 4, box.height - 34)),
		};
	}
	function quote() {
		if (!picked) return;
		onquote?.(quoted(picked.text));
		picked = undefined;
		getSelection()?.removeAllRanges();
	}

	function copyLast() {
		const all = rowsOf(turns, options);
		const keys = [...answerKeys(all)];
		const last = all.find((r) => r.key === keys.at(-1));
		if (last?.kind !== "block" || last.block.kind !== "message") return;
		const whole = turns.find((t) => t.input.id === last.turn)?.input.whole;
		writeClipboard(answerCopy(whole ?? last.block.item.text)).then(
			() => marked("copied").success(m.chat_answer_copied()),
			(err) => toast.error(errText(err)),
		);
	}

	const isMessage = (item: { key: string }) => {
		const r = item as Row;
		return r.kind === "block" && (r.block.kind === "sent" || r.block.kind === "message");
	};

	function keydown(e: KeyboardEvent) {
		if (e.isComposing) return;
		const primary = primaryKey(e);
		const arrow = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
		const field = e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLInputElement;
		if (primary && !e.shiftKey && !e.altKey && e.code === "KeyF") {
			finding = true;
			at = 0;
			void tick().then(() => input?.select());
		} else if (primary && e.altKey && e.code === "KeyC") copyLast();
		else if (primary && e.code === "Quote" && picked) quote();
		// In a box with words the arrows move in the words.
		else if (arrow && e.altKey && !primary && !(field && (e.target as HTMLTextAreaElement).value))
			transcript?.step(arrow, isMessage);
		else return;
		e.preventDefault();
		e.stopPropagation();
	}

	$effect(() => {
		const node = root;
		if (!node) return;
		const gone = () => (picked = undefined);
		// Before the message box reads the same arrows.
		node.addEventListener("keydown", keydown, true);
		node.addEventListener("scroll", gone, true);
		document.addEventListener("selectionchange", selected);
		return () => {
			node.removeEventListener("keydown", keydown, true);
			node.removeEventListener("scroll", gone, true);
			document.removeEventListener("selectionchange", selected);
		};
	});
</script>

{#if finding}
	<div class="find" role="search">
		<input
			bind:this={input}
			bind:value={query}
			oninput={() => (at = 0)}
			type="text"
			class="atlas-field"
			placeholder={m.chat_answer_find()}
			aria-label={m.chat_answer_find()}
			onkeydown={(e) => {
				if (e.key === "Escape") close();
				else if (e.key === "Enter") move(e.shiftKey ? -1 : 1);
				else return;
				e.preventDefault();
				e.stopPropagation();
			}}
		/>
		<span class="count" aria-live="polite"
			>{!query.trim()
				? ""
				: hits.length
					? m.chat_answer_find_count({ at: hits.length - Math.min(at, hits.length - 1), total: hits.length })
					: m.chat_answer_find_none()}</span
		>
		<button
			type="button"
			aria-label={m.chat_answer_find_previous()}
			title={m.chat_answer_find_previous()}
			disabled={!hits.length}
			onclick={() => move(1)}><ChevronUp size={14} /></button
		>
		<button
			type="button"
			aria-label={m.chat_answer_find_next()}
			title={m.chat_answer_find_next()}
			disabled={!hits.length}
			onclick={() => move(-1)}><ChevronDown size={14} /></button
		>
		<button type="button" aria-label={m.common_action_close()} title={m.common_action_close()} onclick={close}
			><X size={14} /></button
		>
	</div>
{/if}
{#if picked}
	<button
		type="button"
		class="quote"
		style:left="{picked.x}px"
		style:top="{picked.y}px"
		onmousedown={(e) => e.preventDefault()}
		onclick={quote}
	>
		<TextQuote size={13} aria-hidden="true" />
		{m.chat_answer_quote()}
		<kbd>{label("cmd-'", IS_MAC)}</kbd>
	</button>
{/if}

<style>
	.find,
	.quote {
		position: absolute;
		z-index: 2;
		display: flex;
		align-items: center;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-raised);
		box-shadow: var(--ca-shadow-sm);
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.find {
		top: calc(var(--corner-room, 0px) + 6px);
		right: 16px;
		gap: 2px;
		max-width: calc(100% - 32px);
		padding: 3px 4px;
	}
	input {
		width: 180px;
		min-width: 0;
		height: 24px;
		padding: 0 6px;
		font: inherit;
		color: inherit;
	}
	.count {
		padding: 0 4px;
		white-space: nowrap;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	button {
		font: inherit;
		color: inherit;
		cursor: default;
	}
	.find button {
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		background: none;
	}
	.find button:disabled {
		opacity: 0.4;
	}
	.find button:not(:disabled):is(:hover, :focus-visible) {
		background: var(--ca-vibrancy-fill);
	}
	.quote {
		gap: 5px;
		padding: 4px 8px;
	}
	kbd {
		font: inherit;
		color: var(--ca-text-secondary);
	}
	/* A plain colour: a highlight pseudo-element does not take the theme's variables in WebKit. */
	:global(::highlight(chat-find)) {
		background-color: rgb(255 176 0 / 45%);
	}
</style>
