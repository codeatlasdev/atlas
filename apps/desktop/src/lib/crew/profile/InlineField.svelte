<!--
  A line (or a few) of text that is edited in place, as the name and role of a crewmate are on its profile: Enter saves
  (modified Enter in a multi-line field), Escape puts back what was saved, leaving the field saves. What is saved,
  and whether the text is allowed, is the owner's (`onsave` / `onrevert`); this only turns keys into those calls.
-->
<script lang="ts">
	let {
		value = $bindable(""),
		multiline = false,
		label,
		placeholder = "",
		dirty,
		invalid = false,
		describedby,
		el = $bindable(),
		onsave,
		onrevert,
		class: cls = "",
	}: {
		value?: string;
		multiline?: boolean;
		label: string;
		placeholder?: string;
		/** The text differs from what is saved: Escape then reverts it instead of leaving the page. */
		dirty: boolean;
		invalid?: boolean;
		describedby?: string;
		el?: HTMLInputElement | HTMLTextAreaElement;
		onsave: () => void;
		onrevert: () => void;
		class?: string;
	} = $props();

	function keydown(e: KeyboardEvent) {
		if (e.key === "Escape") {
			// A clean field lets Escape through (the page closes); a dirty one only gives its edit back.
			if (!dirty) return;
			e.preventDefault();
			e.stopPropagation();
			onrevert();
		} else if (e.key === "Enter" && !e.isComposing && (!multiline || e.metaKey || e.ctrlKey)) {
			e.preventDefault();
			onsave();
		}
	}
</script>

{#if multiline}
	<textarea
		bind:this={el}
		bind:value
		class="inline {cls}"
		class:invalid
		rows={Math.min(8, Math.max(2, value.split("\n").length))}
		maxlength={2000}
		aria-label={label}
		aria-invalid={invalid || undefined}
		aria-describedby={describedby}
		{placeholder}
		onblur={onsave}
		onkeydown={keydown}></textarea>
{:else}
	<input
		bind:this={el}
		bind:value
		class="inline {cls}"
		class:invalid
		type="text"
		autocomplete="off"
		spellcheck="false"
		aria-label={label}
		aria-invalid={invalid || undefined}
		aria-describedby={describedby}
		{placeholder}
		onblur={onsave}
		onkeydown={keydown}
	/>
{/if}

<style>
	.inline {
		width: 100%;
		min-width: 0;
		box-sizing: border-box;
		font: inherit;
		color: var(--ca-text-primary);
		background: transparent;
		border: 1px solid transparent;
		border-radius: 8px;
		padding: 4px 8px;
		margin-left: -8px;
		resize: none;
		transition:
			background 120ms,
			border-color 120ms;
	}
	.inline::placeholder {
		color: var(--ca-text-secondary);
	}
	.inline:hover {
		background: var(--ca-vibrancy-fill);
	}
	.inline:focus-visible {
		outline: none;
		background: var(--ca-surface-base);
		border-color: var(--ca-focus-ring);
	}
	.inline.invalid {
		border-color: var(--ca-semantic-error, #ef4444);
	}
</style>
