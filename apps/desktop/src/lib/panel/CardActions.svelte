<script lang="ts">
	import { Tooltip } from "@codeatlasdev/ui";
	import { Play, RotateCw, ScrollText, Square, SquareTerminal } from "@lucide/svelte";
	import type { Component } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import { kbd } from "#lib/keys.ts";
	import PointerMenu, { type PointerMenuItem } from "#lib/components/PointerMenu.svelte";
	import { tick } from "svelte";

	type Cmd = "start_service" | "stop_service" | "restart_service";
	type Btn = {
		label: string;
		tip: string;
		icon: Component<{ size?: number }>;
		size: number;
		run: () => void;
		off?: boolean;
	};

	/** Hover/focus button strip of a service card: lifecycle (when the stack is up), logs, terminal. A right-click on
	 *  the card opens the same actions as a menu, plus `more`. */
	let {
		running,
		up,
		busy,
		dir,
		onaction,
		onlogs,
		onterminal,
		more,
	}: {
		running: boolean;
		/** The service is running or starting. */
		up: boolean;
		busy: boolean;
		dir: string | null | undefined;
		onaction: (cmd: Cmd) => void;
		onlogs: () => void;
		onterminal: () => void;
		more: PointerMenuItem[];
	} = $props();

	let menu: PointerMenu | undefined = $state();
	/** The menu is made on the first right-click, not once per card. */
	let asked = $state(false);

	export async function openMenu(x: number, y: number) {
		asked = true;
		await tick();
		menu?.openAt(x, y);
	}

	let buttons = $derived.by((): Btn[] => {
		const life: Btn[] = !running
			? []
			: up
				? [
						{
							label: m.panel_service_grid_restart(),
							tip: m.panel_card_actions_restart_tip({ key: kbd("r") }),
							icon: RotateCw,
							size: 13,
							run: () => onaction("restart_service"),
							off: busy,
						},
						{
							label: m.panel_card_actions_stop(),
							tip: m.panel_card_actions_stop(),
							icon: Square,
							size: 12,
							run: () => onaction("stop_service"),
							off: busy,
						},
					]
				: [
						{
							label: m.panel_start_invite_start(),
							tip: m.panel_start_invite_start(),
							icon: Play,
							size: 13,
							run: () => onaction("start_service"),
							off: busy,
						},
					];
		return [
			...life,
			{
				label: m.shell_commands_logs(),
				tip: m.panel_card_actions_logs_tip({ key: m.common_keys_enter() }),
				icon: ScrollText,
				size: 13,
				run: onlogs,
			},
			{
				label: m.panel_service_grid_terminal(),
				tip: dir ? m.panel_card_actions_terminal_in({ dir }) : m.panel_card_actions_terminal_in_root(),
				icon: SquareTerminal,
				size: 13,
				run: onterminal,
			},
		];
	});

	let menuItems = $derived<PointerMenuItem[]>([
		...buttons.filter((b) => !b.off).map((b) => ({ label: b.label, run: b.run, group: 0 })),
		...more,
	]);
</script>

{#if asked}<PointerMenu bind:this={menu} items={menuItems} />{/if}
<div class="btns">
	{#each buttons as b (b.label)}
		<Tooltip content={b.tip} delay={400}>
			{#snippet triggerChild(props)}
				<!-- The kit's own wrapper button would nest this one; the control is the trigger. -->
				<button
					{...props}
					class="b"
					disabled={b.off}
					aria-label={b.label}
					onclick={(e) => {
						e.stopPropagation();
						b.run();
					}}
				>
					<b.icon size={b.size} />
				</button>
			{/snippet}
		</Tooltip>
	{/each}
</div>

<style>
	.btns {
		position: absolute;
		/* Floats on the row's top edge: it covers neither the name nor the row's own two buttons. */
		top: -15px;
		right: 8px;
		display: flex;
		gap: 2px;
		padding: 2px;
		border-radius: 8px;
		background: var(--ca-surface-raised);
		box-shadow: 0 0 0 0.5px var(--ca-outline-subtle);
		opacity: 0;
		transform: translateY(-2px);
		pointer-events: none;
		transition:
			opacity 160ms ease-out,
			transform 200ms cubic-bezier(0.2, 0.8, 0.2, 1);
	}
	:global(.card:hover) .btns,
	:global(.card.focused) .btns,
	:global(.card:focus-within) .btns {
		opacity: 1;
		transform: none;
		pointer-events: auto;
	}
	.b {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: 6px;
		background: transparent;
		color: var(--ca-text-secondary);
	}
	.b:hover:not(:disabled) {
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
	}
	.b:disabled {
		color: var(--ca-text-disabled);
	}
	@media (prefers-reduced-motion: reduce) {
		.btns {
			transition: none;
		}
	}
</style>
