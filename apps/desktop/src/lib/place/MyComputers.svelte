<!--
	The computers of this person on "Computers and servers": one list with this one first, who may enter here and the saved
	SSH hosts that are no machine of the list. Adding one and showing a code for this one are dialogs, opened from the page.
-->
<script module lang="ts">
	import { listen as hear } from "@tauri-apps/api/event";
	import type { AddProgress, AddStep, Share } from "#lib/computers/types.ts";

	/** What is typed, the code on show and the computer being added: they outlive the page. */
	export const page = $state({
		/** The dialog that adds a computer, and the one that shows a code for this one. */
		addOpen: false,
		codeOpen: false,
		target: "",
		share: null as Share | null,
		/** Too many wrong tries ended the code that was on show. */
		ended: false,
		/** Why there is no code to show. */
		refused: "",
		adding: null as {
			target: string;
			done: AddStep[];
			now?: AddStep;
			failed?: string;
			tail?: string;
		} | null,
	});
	let hearing = false;
	function hearProgress() {
		if (hearing) return;
		hearing = true;
		void hear("computers://share_ended", () => {
			if (!page.share) return;
			page.share = null;
			page.ended = true;
		});
		void hear<AddProgress>("computers://progress", ({ payload }) => {
			const job = page.adding;
			if (!job || payload.target !== job.target) return;
			job.tail = payload.tail ?? job.tail;
			if (!payload.done) job.now = payload.step;
			else if (!job.done.includes(payload.step)) job.done.push(payload.step);
		});
	}
</script>

<script lang="ts">
	import { onMount, untrack, type Snippet } from "svelte";
	import { hostCall } from "#lib/host.ts";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { Alert, Button, Dialog, DropdownMenuItem, Spinner, StatusChip, toast } from "@codeatlasdev/ui";
	import { Check, Copy, Pencil, RotateCw, Settings, Trash2 } from "@lucide/svelte";
	import IconAction from "#lib/components/IconAction.svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import { api, errText } from "#lib/api.ts";
	import { coded } from "#lib/hostText.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { openAgents, showTab, type OpenAgent } from "#lib/stores/openAgents.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import LoadError from "#lib/settings/LoadError.svelte";
	import Row from "#lib/settings/Row.svelte";
	import CodeEnded from "#lib/components/pairing/CodeEnded.svelte";
	import CodeField from "#lib/components/pairing/CodeField.svelte";
	import ShortCode from "#lib/components/pairing/ShortCode.svelte";
	import { recognize } from "#lib/components/pairing/recognize.ts";
	import HostItems from "#lib/computers/HostItems.svelte";
	import MachineMore from "#lib/computers/MachineMore.svelte";
	import { ssh } from "#lib/computers/sshHosts.svelte.ts";
	import SshHosts from "#lib/place/SshHosts.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { dateTime, list, relativeTime } from "#lib/i18n/fmt.ts";
	import ComputerMark from "#lib/computers/ComputerMark.svelte";
	import { fail, load, rename, retry } from "#lib/computers/actions.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { hostState, openHostPrompt, restartHost } from "#lib/stores/hostStatus.svelte.ts";
	import { computerOf } from "#lib/computers/runOn.ts";
	import {
		ADD_STEPS,
		addFailure,
		engineName,
		isAddressOf,
		osName,
		rowHint,
		shownLink,
		stateView,
		stepWords,
	} from "#lib/computers/view.ts";
	import type { Access, Computer } from "#lib/computers/types.ts";

	/** What the page puts under the list, above what is read after it: the servers, which share these two acts. */
	let { children }: { children?: Snippet<[(alias: string) => void, (c: Computer) => void]> } = $props();

	const clock = useNow(1000);

	let access = $state<Access[]>([]);
	let aliases = $state<string[]>([]);
	let copied = $state(false);

	/** What this computer calls itself, for a shell that lists no computers. */
	let hostname = $state("");
	onMount(() => {
		hearProgress();
		void load();
		void hostCall<{ hostname: string }>("info")
			.then((r) => (hostname = r.hostname.replace(/\.local$/, "")))
			.catch(() => {});
		void invoke<string[]>("ssh_config_hosts").then(
			(found) => (aliases = dedupeBy(found)),
			() => {},
		);
		const off = listen("computers://changed", () => void loadAccess());
		return () => void off.then((u) => u());
	});

	// On arrival, and again once a host that was older than the app is replaced.
	$effect(() => {
		if (!computers.hostOld) void untrack(loadAccess);
	});

	async function loadAccess() {
		access = await invoke<Access[]>("computer_access").then(
			(list) => dedupeBy(list, (a) => a.id),
			() => access,
		);
	}

	const suggestions = $derived(aliases.filter((a) => !computers.list.some((c) => c.ssh === a)).slice(0, 6));
	const adding = $derived(page.adding);
	const share = $derived(page.share);
	/** A computer added by a server's address is that server's card. */
	const others = $derived(
		computers.list.filter((c) => !c.here && !(c.ssh && crew.servers.some((h) => isAddressOf(h.key, c.ssh!)))),
	);
	const mine = $derived(computers.list.find((c) => c.here));
	const theirs = (id: string) => openAgents().filter((a) => ws.worktree(a.at)?.computer === id);
	const ours = $derived(openAgents().filter((a) => !computers.elsewhere(ws.worktree(a.at)?.computer)));
	const crewHere = $derived(dedupeBy(crew.servers.find((h) => h.key === "")?.crewmates ?? [], (c) => c.id));
	/** Who is on a computer's one line; the rest are a number. */
	const SHOWN = 2;

	/** What the agents listed there are doing, in words that add up to the list. */
	function doing(open: OpenAgent[]): string[] {
		const working = open.filter((a) => a.state === "working").length;
		const waiting = open.filter((a) => a.state === "waiting" || a.state === "blocked").length;
		const rest = open.length - working - waiting;
		return [
			...(working ? [m.computers_agents_working({ count: working })] : []),
			...(waiting ? [m.computers_agents_waiting({ count: waiting })] : []),
			...(rest ? [m.computers_agents_idle({ count: rest })] : []),
		];
	}

	function facts(c: Computer | undefined, open: OpenAgent[]): string {
		const agentWords = open.length
			? doing(open)
			: [c?.agents ? m.computers_agents_working({ count: c.agents }) : m.computers_agents_none()];
		// The version of another computer matters when it is not this one's.
		const ours = updates.info?.app.version;
		const version = c && !c.here ? (c.atlas === ours ? undefined : c.atlas) : ours;
		return [
			...(c ? [osName(c.os)] : []),
			...agentWords,
			...(c && !c.here
				? [
						c.engines.length
							? m.computers_engines_installed({ names: list(c.engines.map(engineName)) })
							: m.computers_engines_none(),
					]
				: []),
			...(version ? [m.place_atlas_version({ version })] : []),
		].join(" · ");
	}
	const left = $derived(share ? Math.max(0, Math.ceil((share.expires_at - clock.now) / 1000)) : 0);
	const clockWords = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

	const seen = $derived(recognize(page.target, "computers"));

	async function add(to = page.target.trim()) {
		if (!to || recognize(to, "computers")?.warn || (page.adding && !page.adding.failed)) return;
		page.target = to;
		page.adding = { target: to, done: [] };
		const job = page.adding;
		try {
			const made = await invoke<Computer>("computer_add", { target: to });
			await load();
			page.adding = null;
			page.target = "";
			marked("added").success(m.computers_added({ name: made.name }));
		} catch (e) {
			job.failed = addFailure(e, to);
		}
	}

	async function showCode() {
		page.codeOpen = true;
		if (share && share.expires_at > clock.now) return;
		copied = false;
		page.ended = false;
		page.refused = "";
		page.share = await invoke<Share>("computer_share")
			.catch(coded)
			.catch((e) => {
				page.refused = errText(e);
				return null;
			});
	}

	async function stopSharing() {
		page.codeOpen = false;
		page.ended = false;
		page.share = null;
		await invoke("computer_share_cancel").catch(coded).catch(fail);
	}

	async function copy() {
		if (!share) return;
		await navigator.clipboard.writeText(share.code);
		copied = true;
	}

	async function remove(c: Computer) {
		const stay = store.projects.filter((p) => computerOf(p, computers.list)?.id === c.id).map((p) => p.name);
		const ok = await confirmDialog(m.computers_remove_title({ name: c.name }), {
			description: [
				stay.length ? m.computers_remove_projects({ names: stay.join(", ") }) : m.computers_remove_nothing(),
				...(c.agents ? [m.computers_remove_agents({ count: c.agents })] : []),
			].join("\n"),
			confirmLabel: m.common_action_remove(),
			destructive: true,
		});
		if (!ok) return;
		await invoke("computer_remove", { id: c.id }).catch(coded).catch(fail);
		await load();
	}

	async function revoke(a: Access) {
		const ok = await confirmDialog(m.computers_revoke_title({ name: a.name }), {
			description: m.computers_revoke_body({ name: a.name }),
			confirmLabel: m.computers_revoke(),
			destructive: true,
		});
		if (!ok) return;
		await invoke("computer_revoke", { id: a.id }).catch(coded).catch(fail);
		await loadAccess();
	}

	function addHost(alias: string) {
		page.addOpen = true;
		void add(alias);
	}

	async function added() {
		await add();
		if (!page.adding) page.addOpen = false;
	}
</script>

{#if computers.hostOld}
	{@const busy = hostState.status === "restarting" || hostState.status === "upgrading"}
	<Alert severity="info" role="status" class="old-host">
		{m.hostd_wire_unknown_command()}
		<div class="again">
			<Button
				size="sm"
				variant="outlined"
				disabled={busy}
				onclick={() => (hostState.ptys.length ? openHostPrompt() : void restartHost())}
			>
				{#snippet leading()}{#if busy}<Spinner size={12} />{/if}{/snippet}
				{hostState.ptys.length ? m.settings_host_action_restart_confirm() : m.settings_host_action_restart()}
			</Button>
		</div>
	</Alert>
{:else if computers.error}
	<LoadError what="computers" error={computers.error} onretry={load} />
{/if}

{#snippet who(open: OpenAgent[], mates: typeof crewHere)}
	{#if open.length || mates.length}
		<div class="chips">
			{#each mates.slice(0, SHOWN) as c (c.id)}
				<button type="button" class="chip" onclick={() => void crewNav.openChat("", c.id)}>
					<CrewmateFace seed={c.id} look={c.look} state="idle" size={20} /><span>{c.name}</span>
				</button>
			{/each}
			{#each open.slice(0, Math.max(0, SHOWN - mates.length)) as a (a.tab.id)}
				<button type="button" class="chip" title={a.name} onclick={() => showTab(a.tab)}>
					<AgentLogo agent={a.agent} size={13} /><span>{a.name}</span>
				</button>
			{/each}
			{#if open.length + mates.length > SHOWN}
				<button type="button" class="chip more-who" onclick={() => (ws.view = "agents")}>
					+{open.length + mates.length - SHOWN}
				</button>
			{/if}
		</div>
	{/if}
{/snippet}

<Group title={m.computers_yours()}>
	<div class="computer">
		<ComputerMark link="live" agents={ours.filter((a) => a.state === "working").length} />
		<div class="what">
			<div class="head">
				<span class="name" title={mine?.name || hostname}
					>{mine?.name || hostname || m.place_this_computer()}</span
				>
				<span class="here">{m.computers_this_one()}</span>
			</div>
			<span class="facts">{facts(mine, ours)}</span>
			{@render who(ours, crewHere)}
		</div>
		<div class="side">
			{#if mine}
				<Button size="sm" variant="ghost" tone="neutral" onclick={() => void showCode()}>
					{m.computers_share_show_here()}
				</Button>
			{/if}
			<MachineMore label={m.computers_more({ name: mine?.name || hostname })}>
				{#if mine}
					<DropdownMenuItem onclick={() => void rename(mine)}>
						{#snippet icon()}<Pencil />{/snippet}
						{m.common_action_rename()}
					</DropdownMenuItem>
				{/if}
				<DropdownMenuItem onclick={() => updates.show()}>
					{#snippet icon()}<Settings />{/snippet}
					{m.shell_commands_settings()}
				</DropdownMenuItem>
			</MachineMore>
		</div>
	</div>
	{#each others as c (c.id)}
		{@const state = stateView(c, clock.now)}
		{@const hint = rowHint(c, clock.now)}
		<div class="computer">
			<ComputerMark link={shownLink(c, clock.now)} agents={c.agents} />
			<div class="what">
				<div class="head">
					<span class="name" title={c.name}>{c.name}</span>
				</div>
				<span class="facts">{facts(c, theirs(c.id))}</span>
				{#if hint}<span class="why">{hint}</span>{/if}
				{#if c.ssh && ssh.tests[c.ssh]}<span class="facts" role="status">{ssh.tests[c.ssh]}</span>{/if}
				{@render who(theirs(c.id), [])}
			</div>
			<div class="side">
				<StatusChip status={state.tone} label={state.label} />
				{#if shownLink(c, clock.now) === "away"}
					<IconAction label={m.computers_try_again()} icon={RotateCw} onclick={() => retry(c.id)} />
				{/if}
				<MachineMore label={m.computers_more({ name: c.name })}>
					<DropdownMenuItem onclick={() => void rename(c)}>
						{#snippet icon()}<Pencil />{/snippet}
						{m.common_action_rename()}
					</DropdownMenuItem>
					<DropdownMenuItem variant="destructive" onclick={() => void remove(c)}>
						{#snippet icon()}<Trash2 />{/snippet}
						{m.common_action_remove()}
					</DropdownMenuItem>
					{#if c.ssh && ssh.saved.includes(c.ssh)}<HostItems alias={c.ssh} />{/if}
				</MachineMore>
			</div>
		</div>
	{/each}
	{#if !computers.ready && !computers.error}
		<div class="computer"><Spinner size={14} /><span class="facts">{m.computers_reading()}</span></div>
	{/if}
</Group>

{@render children?.(addHost, (c) => void remove(c))}

{#if access.length}
	<Group title={m.computers_access_title()}>
		{#each access as a (a.id)}
			<Row
				label={a.name}
				description={m.computers_access_since({
					since: dateTime(a.since, { dateStyle: "medium" }),
					seen: relativeTime(a.last_seen, clock.now),
				})}
			>
				<Button size="sm" variant="ghost" tone="neutral" onclick={() => void revoke(a)}>
					{m.computers_revoke()}
				</Button>
			</Row>
		{/each}
	</Group>
{/if}

<SshHosts onadd={addHost} />

<Dialog
	bind:open={page.addOpen}
	title={m.computers_add_title()}
	description={m.computers_add_description()}
	size="md"
>
	<div class="add" data-add>
		<form
			class="ask"
			onsubmit={(e) => {
				e.preventDefault();
				void added();
			}}
		>
			<CodeField
				where="computers"
				name="computer-target"
				label={m.pairing_field_label_ssh()}
				placeholder={m.pairing_field_placeholder_ssh()}
				bind:value={page.target}
				onsubmit={() => void added()}
			/>
			<Button type="submit" disabled={!page.target.trim() || !!seen?.warn || (!!adding && !adding.failed)}>
				{m.common_action_add()}
			</Button>
		</form>
		<ul class="ways">
			<!-- i18n-ignore: the SSH form, not prose -->
			<li><b>user@host</b> {m.computers_add_way_ssh()}</li>
			<li><b>{m.computers_add_way_code_name()}</b> {m.computers_add_way_code()}</li>
		</ul>
		{#if suggestions.length}
			<div class="from">
				<span>{m.computers_add_from_ssh_config()}</span>
				{#each suggestions as alias (alias)}
					<button type="button" class="alias" onclick={() => (page.target = alias)}>{alias}</button>
				{/each}
			</div>
		{/if}
		{#if adding}
			<ol class="steps" aria-label={m.computers_add_steps()}>
				{#each ADD_STEPS as step (step)}
					{@const done = adding.done.includes(step)}
					{@const current = !done && adding.now === step}
					<li class:done class:current class:failed={current && !!adding.failed}>
						<span class="dot">
							{#if done}<Check size={12} />{:else if current && !adding.failed}<Spinner size={11} />{/if}
						</span>
						{stepWords(step)}
					</li>
				{/each}
			</ol>
			{#if adding.tail && adding.now === "pair" && !adding.done.includes("pair") && !adding.failed}
				<p class="check" role="status">{m.computers_check_tail({ tail: adding.tail })}</p>
			{/if}
			{#if adding.failed}
				<Alert severity="error" title={m.computers_add_failed_title({ target: adding.target })}>
					{adding.failed}
					<div class="again">
						<Button size="sm" variant="outlined" onclick={() => void add(adding!.target)}>
							{m.computers_try_again()}
						</Button>
						<Button size="sm" variant="ghost" onclick={() => (page.adding = null)}
							>{m.common_action_close()}</Button
						>
					</div>
				</Alert>
			{/if}
		{/if}
	</div>
</Dialog>

{#snippet long(timed: boolean)}
	{#if share}
		<div class="code ca-selectable" title={share.code}>
			<span class="start">{share.code.slice(0, -12)}</span><span class="end">{share.code.slice(-12)}</span>
		</div>
		<div class="actions">
			<Button variant={timed ? "filled" : "outlined"} size={timed ? "md" : "sm"} onclick={() => void copy()}>
				{#snippet leading()}{#if copied}<Check size={13} />{:else}<Copy size={13} />{/if}{/snippet}
				{copied ? m.computers_share_copied() : m.computers_share_copy()}
			</Button>
			{#if timed}
				<span class="timer">{m.computers_share_left({ time: clockWords(left) })}</span>
				<Button variant="ghost" onclick={() => void stopSharing()}>{m.computers_share_stop()}</Button>
			{/if}
		</div>
	{/if}
{/snippet}
<Dialog bind:open={page.codeOpen} title={m.computers_share_title()} size="md">
	{#if share && left > 0}
		<div class="share">
			{#if share.short_code}
				<ShortCode code={share.short_code} expiresAt={share.expires_at} hint={m.pairing_hint_computers()} />
				<p class="warning">{m.computers_share_warning()}</p>
				<div class="actions">
					<Button size="sm" variant="outlined" tone="neutral" onclick={() => void stopSharing()}>
						{m.computers_share_stop()}
					</Button>
				</div>
				<details class="behind">
					<summary>{m.pairing_long_link()}</summary>
					<div class="inner">{@render long(false)}</div>
				</details>
			{:else}
				{@render long(true)}
				<p class="warning">{m.computers_share_warning()}</p>
			{/if}
		</div>
	{:else if page.ended}
		<CodeEnded onrenew={() => void showCode()} />
	{:else if page.refused}
		<Alert severity="error">{page.refused}</Alert>
		<div class="actions">
			<Button size="sm" onclick={() => void showCode()}>{m.common_action_retry()}</Button>
		</div>
	{:else if share}
		<p class="facts">{m.computers_share_expired()}</p>
		<div class="actions">
			<Button size="sm" onclick={() => void showCode()}>{m.computers_share_new()}</Button>
		</div>
	{:else}
		<div class="wait"><Spinner size={16} /></div>
	{/if}
</Dialog>

<style>
	.check {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.computer {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 12px;
		min-width: 0;
	}
	.what {
		display: flex;
		flex-direction: column;
		gap: 2px;
		flex: 1;
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
	}
	.name {
		font-size: 13.5px;
		font-weight: 650;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		color: var(--ca-text-primary);
	}
	.facts,
	.why {
		font-size: 12px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.why {
		color: var(--ca-semantic-error);
	}
	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-top: 4px;
		margin-inline-start: -6px;
		min-width: 0;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		max-width: 240px;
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
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	/* The face is drawn low in its box: up, so it centres on the name. */
	.chip :global(svg) {
		flex: none;
	}
	.chip :global(.crewmate-face) {
		translate: 0 -1.5px;
	}
	.chip:hover {
		background: var(--ca-action-hover);
	}
	.more-who {
		flex: none;
		color: var(--ca-text-secondary);
	}
	.wait {
		display: grid;
		place-items: center;
		padding: 24px;
	}
	.side {
		display: flex;
		align-items: center;
		gap: 8px;
		flex: none;
		/* A long state ("Fora do ar desde 14:02") stays on one line; the name gives way. */
		white-space: nowrap;
	}
	.add,
	.share {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding: 14px 16px;
	}
	.ask {
		display: flex;
		gap: 8px;
		align-items: flex-start;
	}
	/* The button stands level with the field's box, under its label. */
	.ask > :global(button) {
		margin-top: 21px;
	}
	.behind summary {
		cursor: pointer;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.behind .inner {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 8px;
		margin-top: 8px;
	}
	.behind .code {
		max-width: 100%;
		box-sizing: border-box;
		font-size: 13px;
	}
	.ask > :global(:first-child) {
		flex: 1;
		min-width: 0;
	}
	.ways {
		list-style: none;
		margin: 0;
		padding: 0;
		font-size: 12px;
		line-height: 1.6;
		color: var(--ca-text-secondary);
	}
	.ways b {
		color: var(--ca-text-primary);
		font-family: var(--ca-font-mono, monospace);
		font-weight: 600;
		margin-right: 4px;
	}
	.from {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		align-items: center;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.alias {
		max-width: 32ch;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		height: 22px;
		padding: 0 8px;
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 11px;
		background: none;
		font: inherit;
		color: var(--ca-text-primary);
	}
	.alias:hover {
		background: var(--ca-action-hover);
	}
	.steps {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 8px 18px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.steps li {
		display: inline-flex;
		align-items: center;
		gap: 6px;
	}
	.steps li.done,
	.steps li.current {
		color: var(--ca-text-primary);
	}
	.steps li.failed {
		color: var(--ca-semantic-error);
	}
	.dot {
		display: inline-grid;
		place-items: center;
		width: 16px;
		height: 16px;
		border-radius: 50%;
		border: 0.5px solid var(--ca-outline-default);
	}
	.done .dot {
		background: color-mix(in oklab, var(--ca-semantic-success) 20%, transparent);
		border-color: var(--ca-semantic-success);
	}
	.failed .dot {
		border-color: var(--ca-semantic-error);
	}
	/* The kit centres its icon on a taller line than the title inherits. */
	.add :global(.ca-alert__title) {
		line-height: 19px;
	}
	.again {
		display: flex;
		gap: 6px;
		margin-top: 8px;
	}
	.code {
		display: flex;
		min-width: 0;
		font-family: var(--ca-font-mono, monospace);
		font-size: 24px;
		font-weight: 600;
		letter-spacing: 0.04em;
		padding: 10px 14px;
		border: 1px dashed var(--ca-outline-default);
		border-radius: 10px;
		color: var(--ca-text-primary);
	}
	/* The middle of a long code is what gives way: the two ends are what a person compares. */
	.start {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.end {
		flex: none;
	}
	.actions {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 10px;
	}
	.timer {
		font-size: 12px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
		margin-right: auto;
	}
	.warning {
		margin: 0;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-semantic-warning);
	}
</style>
