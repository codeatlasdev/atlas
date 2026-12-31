<!--
	One crew server on "Computers and servers": how it is, who works there now and who lives there. The whole card opens
	it. What the person saved about the same machine (an SSH host, a computer added by that address) is in its menu.
-->
<script lang="ts">
	import { Button, DropdownMenuItem, DropdownMenuSeparator } from "@codeatlasdev/ui";
	import { Pencil, RotateCw, Trash2 } from "@lucide/svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { list } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import ServerFace from "#lib/shell/side/ServerFace.svelte";
	import { crew, type ServerEntry } from "#lib/stores/crew.svelte.ts";
	import { rename } from "./actions.ts";
	import { computers } from "./computers.svelte.ts";
	import HostItems from "./HostItems.svelte";
	import MachineMore from "./MachineMore.svelte";
	import { ssh } from "./sshHosts.svelte.ts";
	import type { Computer } from "./types.ts";
	import { isAddressOf } from "./view.ts";

	let {
		server,
		onuse,
		onforget,
	}: {
		server: ServerEntry;
		onuse: (alias: string) => void;
		/** Removes a computer of the person, asking first. */
		onforget: (c: Computer) => void;
	} = $props();

	const label = $derived(crewServerLabel(server.name));
	const conn = $derived(crew.connOf(server));
	const mates = $derived(dedupeBy(server.crewmates, (c) => c.id));
	const aliases = $derived(ssh.saved.filter((a) => isAddressOf(server.key, a)));
	const twins = $derived(computers.list.filter((c) => !c.here && c.ssh && isAddressOf(server.key, c.ssh)));

	const names = (state: string) => mates.filter((c) => c.state === state).map((c) => c.name);
	const working = $derived(names("working"));
	const waiting = $derived(names("needs_you"));
	/** Only a server that answers can say who works there now. */
	const now = $derived(
		conn !== "ok" || !mates.length
			? []
			: [
					...(waiting.length ? [m.computers_server_waiting({ names: list(waiting) })] : []),
					...(working.length ? [m.computers_server_working({ names: list(working) })] : []),
					...(!waiting.length && !working.length ? [m.computers_server_idle()] : []),
				],
	);
	const state = $derived(
		conn === "ok"
			? m.crew_workspace_sidebar_footer_server_online()
			: conn === "updating"
				? m.crew_workspace_sidebar_footer_server_updating()
				: conn === "unreachable"
					? m.crew_workspace_sidebar_footer_server_unreachable()
					: m.crew_workspace_sidebar_footer_server_connecting(),
	);
	const open = () => crewNav.openSettings({ hostKey: server.key });
</script>

<!-- The keyboard's way in is the button that says it; the rest of the card is the same press for the pointer. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
	class="server"
	data-server={server.key}
	onclick={(e) => !(e.target as Element).closest("button") && open()}
>
	<span class="mark"><ServerFace id={server.key} size={40} /></span>
	<div class="facts">
		<p class="name">
			<span class="label" title={label}>{label}</span>
			<span class="state" class:online={conn === "ok"}>{state}</span>
			{#if server.paused}<span class="state">{m.crew_workspace_sidebar_footer_paused()}</span>{/if}
		</p>
		<p class="detail">
			{m.place_server_lives({ count: mates.length })}{#if server.version}{" · " +
					m.place_atlas_version({ version: server.version })}{/if}
		</p>
		{#if now.length}<p class="detail now">{now.join(" · ")}</p>{/if}
		{#each twins as c (c.id)}
			<p class="detail">{m.computers_server_also({ name: c.name })}</p>
		{/each}
		{#each aliases as a (a)}
			{#if ssh.tests[a]}<p class="detail" role="status">{a}: {ssh.tests[a]}</p>{/if}
		{/each}
		{#if mates.length}
			<div class="who">
				{#each mates as c (c.id)}
					<button class="chip" title={c.name} onclick={() => void crewNav.openChat(server.key, c.id)}>
						<CrewmateFace seed={c.id} look={c.look} state="idle" size={20} /><span>{c.name}</span>
					</button>
				{/each}
			</div>
		{/if}
	</div>
	<div class="side">
		{#if conn === "unreachable"}
			<Button size="sm" variant="ghost" onclick={() => void crew.retryServer(server.key)}>
				{#snippet leading()}<RotateCw size={13} />{/snippet}
				{m.common_action_retry()}
			</Button>
		{/if}
		<Button size="sm" variant="outlined" onclick={open}>{m.computers_server_open()}</Button>
		{#if aliases.length || twins.length}
			<MachineMore label={m.computers_more({ name: label })}>
				{#each aliases as a (a)}
					<HostItems alias={a} onuse={twins.length ? undefined : onuse} />
				{/each}
				{#each twins as c (c.id)}
					<DropdownMenuSeparator />
					<DropdownMenuItem onclick={() => void rename(c)}>
						{#snippet icon()}<Pencil />{/snippet}
						{m.common_action_rename()}
					</DropdownMenuItem>
					<DropdownMenuItem variant="destructive" onclick={() => onforget(c)}>
						{#snippet icon()}<Trash2 />{/snippet}
						{m.computers_server_forget_computer()}
					</DropdownMenuItem>
				{/each}
			</MachineMore>
		{:else}
			<!-- The menu comes with what is read later: its room is here from the start. -->
			<span class="no-menu"></span>
		{/if}
	</div>
</div>

<style>
	.server {
		display: flex;
		align-items: center;
		gap: 14px;
		padding: 12px 16px;
		min-width: 0;
		cursor: pointer;
	}
	.server:hover {
		background: color-mix(in oklab, var(--ca-action-hover) 55%, transparent);
	}
	/* As wide as a computer's mark: the words of every card start on one line. */
	.mark {
		display: grid;
		flex: none;
		justify-content: center;
		width: 48px;
	}
	.facts {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	p {
		margin: 0;
	}
	.name {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 13.5px;
		font-weight: 650;
	}
	.label {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.state {
		flex: none;
		font-size: 11px;
		font-weight: 600;
		color: var(--ca-semantic-warning);
	}
	.state.online {
		color: var(--ca-semantic-success);
	}
	.detail {
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.now {
		color: var(--ca-text-primary);
	}
	.who {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-inline-start: -6px;
		min-width: 0;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		max-width: 220px;
		padding: 2px 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		white-space: nowrap;
	}
	.chip span {
		overflow: hidden;
		text-overflow: ellipsis;
	}
	/* The face is drawn low in its box: up, so it centres on the name. */
	.chip :global(svg) {
		flex: none;
		translate: 0 -1.5px;
	}
	.chip:hover {
		background: var(--ca-action-hover);
	}
	.no-menu {
		width: 26px;
	}
	.side {
		display: flex;
		align-items: center;
		gap: 8px;
		flex: none;
		white-space: nowrap;
	}
</style>
