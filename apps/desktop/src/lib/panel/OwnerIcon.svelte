<!-- The picture of one owner of memory: the agent's own logo, the Atlas mark, or what kind of program it is. -->
<script lang="ts">
	import {
		AppWindow,
		Bot,
		Container,
		Globe,
		CodeXml,
		MessageCircle,
		Play,
		Server,
		SquareTerminal,
	} from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { agentLogo } from "#lib/agentLogos.ts";
	import { MARK, MARK_VIEW } from "#lib/onboarding/intro/mark.ts";
	import type { OwnerIcon } from "./owners.ts";

	let { icon, agent, color }: { icon: OwnerIcon; agent?: string; color: string } = $props();

	const ICONS = {
		agent: Bot,
		terminal: SquareTerminal,
		service: Server,
		browser: Globe,
		chat: MessageCircle,
		media: Play,
		code: CodeXml,
		containers: Container,
		app: AppWindow,
	};
</script>

<span class="tile" style:--kind={color} aria-hidden="true">
	{#if icon === "atlas"}
		<svg width="16" height="16" viewBox="0 0 {MARK_VIEW.w} {MARK_VIEW.h}" fill="currentColor">
			{#each MARK as t (t.id)}<path d={t.d} />{/each}
		</svg>
	{:else if icon === "agent" && agentLogo(agent)}
		<AgentLogo {agent} size={18} />
	{:else}
		{@const Icon = ICONS[icon]}
		<Icon size={15} />
	{/if}
</span>

<style>
	.tile {
		display: grid;
		place-items: center;
		flex: none;
		width: 30px;
		height: 30px;
		border-radius: 8px;
		background: color-mix(in oklab, var(--kind) 18%, transparent);
		color: color-mix(in oklab, var(--kind) 70%, var(--ca-text-primary));
	}
</style>
