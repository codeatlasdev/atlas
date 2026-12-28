<!--
	Marking a part of a picture: drag a rectangle, or move and resize it with the arrows, say what about it, and it goes to
	the message box.
-->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import { MIDDLE, nudge, rectOf, type Point, type Rect } from "./region.ts";

	let {
		url,
		name,
		maxWidth,
		maxHeight,
		onmark,
	}: {
		url: string;
		name: string;
		maxWidth?: number | undefined;
		maxHeight?: number | undefined;
		onmark: (rect: Rect, words: string) => unknown;
	} = $props();

	let rect = $state.raw(MIDDLE);
	let words = $state("");
	let input = $state<HTMLInputElement>();
	let from: Point | undefined;
	const hint = $props.id();

	function point(e: PointerEvent): Point {
		const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
		return { x: (e.clientX - box.left) / box.width, y: (e.clientY - box.top) / box.height };
	}

	function keydown(e: KeyboardEvent) {
		if (e.key === "Enter") {
			e.preventDefault();
			input?.focus();
		} else if (e.key.startsWith("Arrow")) {
			e.preventDefault();
			rect = nudge(rect, e.key, e.shiftKey);
		}
	}

	const focused = (node: HTMLElement) => node.focus();
</script>

<form
	class="mark"
	onsubmit={(e) => {
		e.preventDefault();
		// A press that never became a rectangle marks nothing.
		if (rect.w > 0.005 && rect.h > 0.005) onmark(rect, words.trim());
	}}
>
	<div class="frame">
		<img
			src={url}
			alt={name}
			draggable="false"
			style:max-width={maxWidth ? `${maxWidth}px` : undefined}
			style:max-height={maxHeight ? `${maxHeight}px` : undefined}
		/>
		<div
			class="area"
			role="application"
			tabindex="0"
			aria-label={m.chat_picture_mark_box()}
			aria-describedby={hint}
			{@attach focused}
			onkeydown={keydown}
			onpointerdown={(e) => {
				e.preventDefault();
				e.currentTarget.focus();
				e.currentTarget.setPointerCapture(e.pointerId);
				from = point(e);
				rect = rectOf(from, from);
			}}
			onpointermove={(e) => from && (rect = rectOf(from, point(e)))}
			onpointerup={() => (from = undefined)}
			onpointercancel={() => (from = undefined)}
		>
			<div
				class="region"
				style:left="{rect.x * 100}%"
				style:top="{rect.y * 100}%"
				style:width="{rect.w * 100}%"
				style:height="{rect.h * 100}%"
			></div>
		</div>
	</div>
	<p id={hint}>{m.chat_picture_mark_hint()}</p>
	<div class="say">
		<input
			class="atlas-field"
			bind:this={input}
			bind:value={words}
			placeholder={m.chat_picture_mark_words()}
			aria-label={m.chat_picture_mark_words()}
		/>
		<button type="submit">{m.chat_picture_mark_add()}</button>
	</div>
</form>

<style>
	.mark {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 8px;
		max-width: 100%;
		margin: auto;
	}
	.frame {
		position: relative;
		max-width: 100%;
	}
	img {
		display: block;
		max-width: 100%;
	}
	.area {
		position: absolute;
		inset: 0;
		overflow: hidden;
		cursor: crosshair;
		touch-action: none;
		outline: none;
	}
	.region {
		position: absolute;
		box-sizing: border-box;
		border: 2px solid var(--chat-accent, var(--ca-brand-main));
		/* What is outside steps back. */
		box-shadow: 0 0 0 100vmax rgb(0 0 0 / 0.45);
	}
	.area:focus-visible .region {
		border-style: dashed;
	}
	p {
		margin: 0;
		font-size: 11.5px;
		text-align: center;
		color: var(--ca-text-secondary);
	}
	.say {
		display: flex;
		flex-wrap: wrap;
		justify-content: center;
		gap: 6px;
		width: min(480px, 100%);
	}
	input,
	button {
		height: 30px;
		padding: 0 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-raised);
		font: inherit;
		color: var(--ca-text-primary);
	}
	input {
		flex: 1;
		min-width: 160px;
	}
	button {
		cursor: default;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
</style>
