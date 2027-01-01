<script lang="ts">
	import { getContext, type Snippet } from "svelte";
	import { OWNER_ONLY, type OwnerOnly } from "#lib/settings/ownerOnly.ts";

	let {
		label,
		description,
		id,
		stack = false,
		children,
		lead,
		state,
		below,
	}: {
		label: string;
		description?: string;
		/** Search result id; the matching row is scrolled into view and flashed. */
		id?: string;
		/** Control under the text instead of beside it (wide controls). */
		stack?: boolean;
		children?: Snippet;
		/** Icon or logo before the label (an agent, a device). */
		lead?: Snippet;
		/** How it stands, beside the name: a `StatusChip`. Never loose text among the buttons. */
		state?: Snippet;
		/** Full-width content under the row (previews, notices). */
		below?: Snippet;
	} = $props();

	// Inside a section only the owner may change: say so under the row's own text (the control is off).
	const ownerOnly = getContext<OwnerOnly | undefined>(OWNER_ONLY);
</script>

<div class="row" class:stack data-setting={id}>
	<div class="main">
		<div class="ident">
			{#if lead}<span class="lead">{@render lead()}</span>{/if}
			<div class="text">
				<span class="name"
					><span class="label">{label}</span>{#if state}{@render state()}{/if}</span
				>
				{#if description}<span class="desc">{description}</span>{/if}
				{#if ownerOnly?.reason}<span class="desc reason">{ownerOnly.reason}</span>{/if}
			</div>
		</div>
		{#if children}<div class="control">{@render children()}</div>{/if}
	</div>
	{#if below}<div class="below">{@render below()}</div>{/if}
</div>

<style>
	.row {
		padding: 13px 16px;
		min-width: 0;
	}
	.main {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-wrap: wrap;
		gap: 10px 24px;
	}
	/* The icon and the text are one group: the free width of the row goes between the group and the control, never
	   between an icon and the name it belongs to. */
	.ident {
		display: flex;
		align-items: center;
		gap: 12px;
		/* A label never gets a column under 20ch: when the control would take it, the control goes under the text. */
		flex: 1 1 24ch;
		min-width: 0;
	}
	.lead {
		display: grid;
		place-items: center;
		flex-shrink: 0;
		width: 28px;
		height: 28px;
		color: var(--ca-text-secondary);
	}
	.stack .main {
		flex-wrap: nowrap;
		flex-direction: column;
		align-items: stretch;
		gap: 10px;
	}
	.stack .ident {
		flex: none;
	}
	.stack .text {
		flex: 1;
		max-width: none;
	}
	.text {
		display: flex;
		flex-direction: column;
		gap: 3px;
		flex: 0 1 auto;
		min-width: 0;
		max-width: 62ch;
	}
	.name {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
	}
	.label {
		font-size: 13px;
		font-weight: 550;
		color: var(--ca-text-primary);
	}
	.desc {
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
		/* Versions and paths of the agents listed under one another: their digits line up. */
		font-variant-numeric: tabular-nums;
	}
	.control {
		flex-shrink: 0;
		margin-left: auto;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 8px;
		min-width: 0;
	}
	.stack .control {
		margin-left: 0;
		flex-shrink: 1;
		flex-wrap: wrap;
		justify-content: flex-start;
	}
	.below {
		margin-top: 10px;
	}
	/* Its content is often conditional: nothing to say takes no room. */
	.below:not(:has(*)) {
		display: none;
	}
	.row:global(.flash) {
		animation: flash 1.4s ease-out;
	}
	@keyframes flash {
		0%,
		40% {
			background: color-mix(in oklab, var(--ca-brand-main) 14%, transparent);
		}
	}
</style>
