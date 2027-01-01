<script lang="ts">
	/** Sidebar footer: update pill, terminal-host chip, the project strip (which adds and finds projects), Settings. */
	import { Spinner } from "@codeatlasdev/ui";
	import { Server, Sparkles, TerminalSquare } from "@lucide/svelte";
	import Tip from "#lib/components/Tip.svelte";
	import { chipFor } from "#lib/hostStatus.ts";
	import SideFooter from "#lib/shell/side/SideFooter.svelte";
	import SidePlace from "#lib/shell/side/SidePlace.svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import SpaceDots from "#lib/shell/SpaceDots.svelte";
	import { hostState, openHostPrompt } from "#lib/stores/hostStatus.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	let chip = $derived(chipFor(hostState));
	/** Something to decide opens the restart prompt; the calm "version differs" chip opens Settings. */
	const openChip = () => (chip?.tone === "warn" ? openHostPrompt() : updates.show("updates"));
</script>

<SideFooter>
	{#if updates.pill}
		<button
			class="pill"
			onclick={updates.showWhatsNew}
			aria-label={m.shell_commands_update_to({ version: updates.release?.version ?? "" })}
		>
			<Sparkles size={14} />
			<span>{m.shell_commands_update_to({ version: updates.release?.version ?? "" })}</span>
		</button>
	{/if}
	{#if chip}
		<Tip label={chip.detail || chip.label} side="top">
			{#snippet child(props)}
				<button
					{...props}
					class="host {chip.tone}"
					disabled={chip.tone === "busy"}
					onclick={openChip}
					aria-label={chip.label}
				>
					{#if chip.tone === "busy"}<Spinner size={12} />{:else}<TerminalSquare size={14} />{/if}
					<span>{chip.label}</span>
				</button>
			{/snippet}
		</Tip>
	{/if}
	<SpaceDots />
	{#snippet place()}
		<SidePlace
			icon={Server}
			label={m.place_computers_title()}
			active={ws.view === "computers"}
			onclick={() => (ws.view = "computers")}
		/>
	{/snippet}
</SideFooter>

<style>
	.pill {
		position: relative;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 7px;
		height: 28px;
		padding: 0 12px;
		border: 0;
		border-radius: 999px;
		font: inherit;
		font-size: 12px;
		font-weight: 600;
		cursor: pointer;
		color: var(--ca-brand-main);
		animation: rise 260ms var(--ca-ease-spring, ease-out);
		background: color-mix(in oklab, var(--ca-brand-main) 12%, var(--ca-surface-raised));
		box-shadow:
			0 0 0 0.5px color-mix(in oklab, var(--ca-brand-main) 45%, transparent),
			0 0 14px -2px color-mix(in oklab, var(--ca-brand-main) 45%, transparent);
		transition:
			transform 120ms ease-out,
			box-shadow 160ms ease-out;
	}
	.pill:hover {
		box-shadow:
			0 0 0 0.5px var(--ca-brand-main),
			0 0 18px -1px color-mix(in oklab, var(--ca-brand-main) 60%, transparent);
	}
	.pill:active {
		transform: scale(0.98);
	}
	@media (prefers-reduced-motion: no-preference) {
		.pill {
			animation: rise 260ms var(--ca-ease-spring, ease-out);
		}
	}
	/* A still glow on a pseudo-element: the blurred shadow is painted once, and an update that waits does not loop. */
	.pill::after {
		content: "";
		position: absolute;
		inset: 0;
		border-radius: inherit;
		box-shadow:
			0 0 0 0.5px color-mix(in oklab, var(--ca-brand-main) 55%, transparent),
			0 0 20px 0 color-mix(in oklab, var(--ca-brand-main) 55%, transparent);
		opacity: 0.6;
		pointer-events: none;
	}
	@keyframes rise {
		from {
			transform: translateY(6px);
			opacity: 0;
		}
	}
	.host {
		display: flex;
		align-items: center;
		gap: 7px;
		height: 26px;
		padding: 0 10px;
		border: 0;
		border-radius: 7px;
		font: inherit;
		font-size: 11.5px;
		font-weight: 500;
		text-align: left;
		cursor: pointer;
		color: var(--ca-text-secondary);
		background: var(--ca-vibrancy-fill);
	}
	.host span {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.host.warn {
		color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 12%, transparent);
	}
	.host.warn:hover {
		background: color-mix(in oklab, var(--ca-semantic-warning) 20%, transparent);
	}
	.host.info:hover {
		color: var(--ca-text-primary);
	}
	.host.busy {
		cursor: default;
	}
</style>
