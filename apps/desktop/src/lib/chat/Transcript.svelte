<!--
	The windowed list of the thread: rows of unequal height, only the ones near the view in the page. The row being read
	stays put while rows above it change size (a late measure, a fold, older history); the end is followed only while the
	reader is at it, and any scroll up lets go. "Jump to latest" says how many rows are new. No timer and no animation
	frame runs while nothing changes.
-->
<script lang="ts" generics="Item extends { key: string; quiet?: boolean }">
	import { ArrowDown } from "@lucide/svelte";
	import { flushSync, onMount, untrack, type Snippet } from "svelte";
	import { SvelteSet } from "svelte/reactivity";
	import { m } from "#lib/i18n/m.ts";
	import { Heights, windowFor } from "#lib/virtual.ts";
	import { anchors, newSince, restore, type Anchor } from "./scroll.ts";

	let {
		items,
		row,
		place,
		keep,
		fromTop = false,
	}: {
		items: readonly Item[];
		/** Given the item itself: an index would name another row while the window moves. */
		row: Snippet<[Item]>;
		/** Where to start: what `position()` returned before (coming back from a child's run). Default: the end. */
		place?: Anchor[] | undefined;
		/** The row whose first line is not followed past the top: the answer being written. */
		keep?: string | undefined;
		/** Fewer rows than the view stand at its top instead of its end. */
		fromTop?: boolean | undefined;
	} = $props();

	const heights = new Heights(48);
	let el = $state<HTMLDivElement>();
	let rev = $state(0);
	let scrollTop = $state(0);
	let viewH = $state(600);
	let following = $state(untrack(() => !place));
	/** Rows that arrived while the reader was there: they ease in once. */
	const fresh = new SvelteSet<string>();
	let lastTop = 0;
	let flashed = $state<string>();
	let seen = new Set<string>();
	let known: Set<string> | undefined;
	let held: Anchor[] = [];

	const keys = $derived(items.map((i) => i.key));
	const win = $derived.by(() => {
		void rev;
		heights.resize(keys.length, keys);
		return windowFor(heights, scrollTop, viewH, 6);
	});
	const total = $derived((void rev, void win, heights.total));
	const offset = $derived((void rev, void total, heights.top(win.first)));
	/** Drawn down to the end: the browser knows how tall those rows are, so the end is never where a guess puts it. */
	const tail = $derived(win.last === keys.length);
	const unread = $derived(following ? 0 : newSince(seen, items));
	const away = $derived(!following && total - scrollTop - viewH > 48);

	function scrollTo(top: number) {
		if (!el) return;
		el.scrollTop = top;
		lastTop = scrollTop = el.scrollTop;
	}
	/** The end is followed until the kept row's first line reaches the top; then the reader stays there, once per row. */
	let kept: string | undefined;
	let stopped: string | undefined;
	$effect.pre(() => {
		if (keep) kept = keep;
	});
	function toEnd() {
		if (!el) return;
		const row = kept !== stopped && el.querySelector(`[data-key="${CSS.escape(kept ?? "")}"]`);
		if (row) {
			const top = row.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop;
			// Far enough from the end that the scroll event does not read as "at the end".
			if (el.scrollHeight - el.clientHeight - top > 4) {
				stopped = kept;
				letGo();
				return scrollTo(top);
			}
		}
		scrollTo(el.scrollHeight);
	}
	/** Before something moves the content: what the reader is looking at. */
	const remember = (list: readonly string[]) => (held = anchors(list, heights, el?.scrollTop ?? 0, viewH));
	function settle() {
		if (following) return toEnd();
		const top = restore(held, keys, heights);
		if (top !== undefined) scrollTo(top);
	}

	// The rows changed: anchor on the old list and its heights, before the window derives the new one.
	let before: readonly string[] = [];
	$effect.pre(() => {
		const next = keys;
		untrack(() => {
			if (!following) remember(before);
			if (known) for (const key of next) if (!known.has(key)) fresh.add(key);
			known = new Set(next);
		});
		before = next;
	});
	$effect(() => {
		void keys;
		void rev;
		untrack(() => (measureNew() ? rev++ : settle()));
	});
	// Rows drawn because the reader moved or the pane grew: measured at once, and only a new height moves anything.
	$effect(() => {
		void win;
		untrack(() => {
			if (!guessed.size) return;
			if (!following) remember(keys);
			if (measureNew()) rev++;
		});
	});
	// A view that changed height holds the end; a reader elsewhere is left where the browser has them.
	$effect(() => {
		void viewH;
		untrack(() => following && toEnd());
	});
	$effect(() => {
		if (!fresh.size) return;
		const done = setTimeout(() => fresh.clear(), 200);
		return () => clearTimeout(done);
	});

	function onscroll() {
		if (!el) return;
		const top = el.scrollTop;
		const rest = el.scrollHeight - top - el.clientHeight;
		const up = top < lastTop - 1;
		lastTop = scrollTop = top;
		if (up && rest > 1) letGo();
		else if (rest < 4) following = true;
	}

	/** The page moves smoothly after a turn of the wheel: words that come before it does must not take it back. */
	function onwheel(e: WheelEvent) {
		if (e.deltaY < 0 && el && el.scrollTop > 0) letGo();
	}

	function letGo() {
		if (!following) return;
		following = false;
		seen = new Set(keys);
	}

	const els = new Map<Element, number>();
	/** Rows still drawn at a guessed height. */
	const guessed = new Set<Element>();
	let ro: ResizeObserver | undefined;

	/** Before the frame is painted: the observer may only get to a new row in the next one, and the thread would jump. */
	function measureNew() {
		let moved = false;
		for (const node of guessed) {
			const h = (node as HTMLElement).offsetHeight;
			if (h > 0 && heights.set(els.get(node)!, h)) moved = true;
		}
		guessed.clear();
		return moved;
	}

	function measured(entries: ResizeObserverEntry[]) {
		if (!following) remember(keys);
		let moved = false;
		for (const { target } of entries) {
			const i = els.get(target);
			const h = (target as HTMLElement).offsetHeight;
			if (i !== undefined && h > 0 && heights.set(i, h)) moved = true;
		}
		if (!moved) return;
		rev++;
		flushSync();
		settle();
	}

	function measure(node: HTMLElement, i: number) {
		els.set(node, i);
		guessed.add(node);
		ro?.observe(node);
		return {
			update: (next: number) => void els.set(node, next),
			destroy() {
				els.delete(node);
				guessed.delete(node);
				ro?.unobserve(node);
			},
		};
	}

	onMount(() => {
		ro = new ResizeObserver(measured);
		for (const node of els.keys()) ro.observe(node);
		if (place) {
			held = place;
			letGo();
			settle();
		} else toEnd();
		return () => ro?.disconnect();
	});

	/** Before the reader opens or closes something: it must not be scrolled away from them. */
	export const hold = letGo;
	export const position = (): Anchor[] => anchors(keys, heights, el?.scrollTop ?? 0, viewH);
	/** Brings the first row whose key starts with `prefix` to the middle, and flashes it once. */
	export function reveal(prefix: string) {
		const i = keys.findIndex((k) => k.startsWith(prefix));
		if (i < 0 || !el) return;
		letGo();
		scrollTo(Math.max(0, heights.top(i) - viewH / 3));
		flashed = keys[i];
		setTimeout(() => (flashed = undefined), 900);
	}
	/** To the previous (-1) or next (1) wanted row from the top of the view; past the last one, to the end. */
	export function step(direction: 1 | -1, wanted: (item: Item) => boolean) {
		if (!el) return;
		const from = el.scrollTop;
		let found: number | undefined;
		for (let i = 0; i < items.length; i++) {
			if (!wanted(items[i]!)) continue;
			const top = heights.top(i);
			if (direction < 0 ? top < from - 4 : top > from + 4) found = i;
			if (found !== undefined && direction > 0) break;
		}
		if (found === undefined) return direction > 0 ? jump() : undefined;
		letGo();
		scrollTo(heights.top(found));
		const key = keys[found];
		flashed = key;
		setTimeout(() => flashed === key && (flashed = undefined), 900);
	}
	export function jump() {
		stopped = kept;
		following = true;
		toEnd();
	}
</script>

<div class="wrap">
	<div
		class="scroll"
		data-corner-scroll
		role="log"
		aria-live="off"
		aria-label={m.chat_log()}
		bind:this={el}
		bind:clientHeight={viewH}
		{onscroll}
		{onwheel}
	>
		<div
			class="space"
			class:tail
			class:top={fromTop}
			style:height={tail ? undefined : `${total}px`}
			style:padding-top={tail ? `${offset}px` : undefined}
		>
			<!-- `top`, never a transform: WebKit of macOS 26 leaves it out when it places a menu or a hint anchored in a row. -->
			<div class="win" style:top={tail ? undefined : `${offset}px`}>
				{#each items.slice(win.first, win.last) as item, j (item.key)}
					<div
						class="row"
						data-key={item.key}
						class:fresh={fresh.has(item.key)}
						class:flashed={item.key === flashed}
						use:measure={win.first + j}
					>
						<div class="column">{@render row(item)}</div>
					</div>
				{/each}
			</div>
		</div>
	</div>
	<!-- A view a few lines tall is scrolled as easily, and the button would lie on all of it. -->
	{#if viewH >= 72 && (away || unread > 0)}
		<button type="button" class="jump" onclick={jump}>
			<ArrowDown size={13} aria-hidden="true" />
			{m.chat_jump_latest()}
			{#if unread > 0}<span class="count">{m.chat_new_count({ count: unread })}</span>{/if}
		</button>
	{/if}
</div>

<style>
	.wrap {
		position: relative;
		display: flex;
		flex-direction: column;
		flex: 1;
		min-height: 0;
	}
	.scroll {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-height: 0;
		overflow-x: hidden;
		overflow-y: auto;
		overflow-anchor: none;
	}
	/* A short conversation sits above the message box, not at the top of an empty pane. */
	.space {
		position: relative;
		flex: none;
		margin-top: auto;
		overflow: hidden;
	}
	.space.top {
		margin-top: 0;
	}
	.win {
		position: absolute;
		inset: 0 0 auto 0;
	}
	.tail > .win {
		position: static;
	}
	.row {
		display: flow-root;
		padding: 0 20px;
	}
	.column {
		max-width: 736px;
		margin: 0 auto;
		padding: 3px 0;
		min-width: 0;
	}
	.flashed .column {
		animation: flash 900ms ease-out;
		border-radius: 8px;
	}
	@keyframes flash {
		from {
			background: color-mix(in oklab, var(--chat-accent) 25%, transparent);
		}
	}
	.fresh .column {
		animation: enter 160ms var(--ease);
	}
	@keyframes enter {
		from {
			opacity: 0;
			transform: translateY(4px);
		}
	}
	.jump {
		position: absolute;
		bottom: 8px;
		left: 50%;
		translate: -50% 0;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 5px 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		background: var(--ca-surface-raised);
		box-shadow: var(--ca-shadow-sm);
		font: inherit;
		font-size: 12px;
		white-space: nowrap;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.count {
		color: var(--chat-accent);
		font-weight: 600;
	}
</style>
