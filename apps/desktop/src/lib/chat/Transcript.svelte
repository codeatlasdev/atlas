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
	}: {
		items: readonly Item[];
		/** Given the item itself: an index would name another row while the window moves. */
		row: Snippet<[Item]>;
		/** Where to start: what `position()` returned before (coming back from a child's run). Default: the end. */
		place?: Anchor[] | undefined;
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
	const toEnd = () => el && scrollTo(el.scrollHeight);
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

	/**
	 * Only a person lets go of the end. The browser and the thread move it too (a shorter pane, rows measured again, a
	 * clamp), and those look the same in `scroll`: so a move counts when the wheel, a finger, a key or the pointer just
	 * said someone is scrolling. A flick keeps sending wheel events; a held pointer is the scrollbar or a selection.
	 */
	let movedAt = -Infinity;
	/** When something in the rows last came or went. */
	let drawnAt = -Infinity;
	let pressed = false;
	const moving = () => (movedAt = performance.now());
	const press = () => ((pressed = true), moving());
	const release = () => {
		if (pressed) moving();
		pressed = false;
	};

	function onscroll() {
		if (!el) return;
		const top = el.scrollTop;
		const rest = el.scrollHeight - top - el.clientHeight;
		const up = top < lastTop - 1;
		lastTop = scrollTop = top;
		const now = performance.now();
		if (up && rest > 1 && (pressed || now - movedAt < 500)) letGo();
		else if (rest < 4) following = true;
		// Nobody scrolled and something was just drawn: the browser cut the position to what was there in between.
		else if (following && now - drawnAt < 250) toEnd();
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
		const drawing = new MutationObserver(() => (drawnAt = performance.now()));
		drawing.observe(el!, { childList: true, subtree: true });
		if (place) {
			held = place;
			letGo();
			settle();
		} else toEnd();
		return () => {
			ro?.disconnect();
			drawing.disconnect();
		};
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
	export function jump() {
		following = true;
		toEnd();
	}
</script>

<svelte:window onpointerup={release} onpointercancel={release} />

<div class="wrap">
	<!-- The handlers act on nothing: they tell a person's scrolling from the page's. -->
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<div
		class="scroll"
		data-corner-scroll
		role="log"
		aria-live="off"
		aria-label={m.chat_log()}
		bind:this={el}
		bind:clientHeight={viewH}
		{onscroll}
		onwheel={moving}
		ontouchmove={moving}
		onkeydown={moving}
		onpointerdown={press}
	>
		<div class="space" class:tail style:height={tail ? undefined : `${total}px`}>
			<div
				class="win"
				style:transform={tail ? undefined : `translateY(${offset}px)`}
				style:margin-top={tail ? `${offset}px` : undefined}
			>
				{#each items.slice(win.first, win.last) as item, j (item.key)}
					<div
						class="row"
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
	{#if away || unread > 0}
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
