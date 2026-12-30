<!--
	The agents by their names, who spoke with whom, every message, and the switch that stops all of them.
-->
<script lang="ts">
	import { Alert, Button, EmptyState, Spinner, Switch, toast } from "@codeatlasdev/ui";
	import Art from "#lib/art/Art.svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import ComputerTag from "#lib/computers/ComputerTag.svelte";
	import { load } from "#lib/computers/actions.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { agentStateLabel } from "#lib/agentState.ts";
	import { agents, type AgentState } from "#lib/stores/agents.svelte.ts";
	import { plain } from "#lib/stores/openAgents.ts";
	import { errText } from "#lib/api.ts";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { goTo, tabOf } from "./go.ts";
	import { mail } from "./mail.svelte.ts";
	import MailSlip from "./MailSlip.svelte";
	import Party from "./Party.svelte";
	import { engineOf, pairs, splitName, talks } from "./view.ts";

	// The list was read once: what an agent does since comes from its events here, and from a new read for the ones of
	// another computer, whose events do not arrive.
	const every = useNow(5_000);
	let read = 0;
	$effect(() => {
		if (read++ && every.now) void mail.loadNames().catch(() => {});
	});

	$effect(() => {
		void mail.load();
		if (!computers.ready) void load();
	});

	const clock = useNow(30_000);
	const newest = $derived(pairs(mail.list).reverse());
	const spoke = $derived(talks(mail.list));
	const STATES = ["working", "waiting", "blocked", "done", "idle"];
	const stateWords = (s: string) => (STATES.includes(s) ? agentStateLabel(s as AgentState) : s);

	const toggle = (on: boolean) => void mail.setQuiet(!on).catch((e) => toast.error(errText(e)));
</script>

<div class="talk">
	<section class="switch" class:off={mail.quiet}>
		<div>
			<b>{mail.quiet ? m.mail_quiet_on_title() : m.mail_quiet_off_title()}</b>
			<span>{mail.quiet ? m.mail_quiet_on_body() : m.mail_quiet_off_body()}</span>
		</div>
		<Switch checked={!mail.quiet} aria-label={m.mail_quiet_switch()} onchange={toggle} />
	</section>
	{#if mail.error}
		<Alert severity="error" title={m.mail_load_error()}>
			{mail.error}
			<Button size="sm" variant="outlined" onclick={() => void mail.load()}>{m.computers_try_again()}</Button>
		</Alert>
	{:else if !mail.ready}
		<div class="wait"><Spinner size={16} /></div>
	{:else}
		<div class="columns">
			<div class="left">
				<h2>{m.mail_agents()} <span>{mail.names.length}</span></h2>
				{#each mail.names as a (a.name)}
					{@const tab = tabOf(a.name, a.tab)}
					{@const status = tab && agents.status[tab.id]}
					<svelte:element
						this={tab ? "button" : "div"}
						role={tab ? "button" : undefined}
						class="agent"
						onclick={tab ? () => goTo(tab) : undefined}
					>
						<span class="logo"><AgentLogo agent={a.engine} size={14} /></span>
						<span class="names">
							<span class="line">
								<b>{splitName(a.name).worktree}/{splitName(a.name).agent}</b>
								<ComputerTag id={a.computer} />
							</span>
							<span class="now">{plain((status ? status.last_message || status.prompt : a.now) ?? "")}</span>
						</span>
						<span class="state">{stateWords(status ? status.state : a.state)}</span>
					</svelte:element>
				{:else}
					<p class="none">{m.mail_agents_none()}</p>
				{/each}
				{#if spoke.length}
					<h2>{m.mail_spoke()}</h2>
					{#each spoke as t (t.a + t.b)}
						<div class="pair">
							<Party name={t.a} /><span class="with">↔</span><Party name={t.b} />
							<span class="count">{m.mail_count({ count: t.count })} · {relativeTime(t.last, clock.now)}</span
							>
						</div>
					{/each}
				{/if}
			</div>
			<div class="right">
				<h2>{m.mail_messages()} <span>{mail.list.length}</span></h2>
				{#each newest as pair (pair.first.id)}
					<MailSlip {pair} />
				{:else}
					<EmptyState title={m.mail_none_title()} description={m.mail_none_body()}>
						{#snippet art()}<Art scene="no-agents" />{/snippet}
					</EmptyState>
				{/each}
			</div>
		</div>
	{/if}
</div>

<style>
	.talk {
		flex: 1;
		overflow: auto;
		padding: 0 20px 20px;
		display: flex;
		flex-direction: column;
		gap: 12px;
		container-type: inline-size;
	}
	.switch {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		padding: 10px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 12px;
		background: var(--ca-surface-raised);
		font-size: 12.5px;
	}
	.switch.off {
		border-color: var(--ca-semantic-warning);
		background: color-mix(in oklab, var(--ca-semantic-warning) 10%, transparent);
	}
	.switch div {
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
	}
	.switch span {
		color: var(--ca-text-secondary);
	}
	.columns {
		display: grid;
		grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);
		gap: 20px;
		align-items: start;
	}
	@container (max-width: 760px) {
		.columns {
			grid-template-columns: minmax(0, 1fr);
		}
	}
	.left,
	.right {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	h2 {
		margin: 6px 0 0;
		font-size: 12px;
		font-weight: 650;
		color: var(--ca-text-secondary);
	}
	.agent {
		display: flex;
		align-items: flex-start;
		gap: 10px;
		width: 100%;
		padding: 6px 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		text-align: left;
		color: var(--ca-text-primary);
	}
	button.agent:hover {
		background: var(--ca-action-hover);
	}
	.logo,
	.state {
		display: inline-flex;
		align-items: center;
		height: 18px;
	}
	.line {
		height: 18px;
	}
	.names {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
	}
	.line {
		display: flex;
		gap: 6px;
		min-width: 0;
		align-items: center;
	}
	b,
	.now {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}
	.now,
	.state,
	.count,
	.none {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.state {
		flex: none;
	}
	.pair {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 2px 4px;
		font-size: 12px;
		padding: 2px 4px;
	}
	.count {
		margin-left: auto;
	}
	.with {
		color: var(--ca-text-secondary);
	}
	.wait {
		display: grid;
		place-items: center;
		padding: 24px;
	}
</style>
