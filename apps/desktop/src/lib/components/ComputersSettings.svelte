<!-- Settings > Computers: this one first, then the others; add one, share this one, and who may enter here. -->
<script module lang="ts">
	import { listen as hear } from "@tauri-apps/api/event";
	import type { AddProgress, AddStep, Share } from "#lib/computers/types.ts";

	/** What is typed, the code on show and the computer being added: they outlive the settings page. */
	export const page = $state({
		target: "",
		share: null as Share | null,
		adding: null as { target: string; done: AddStep[]; now?: AddStep; failed?: string } | null,
	});
	let hearing = false;
	function hearProgress() {
		if (hearing) return;
		hearing = true;
		void hear<AddProgress>("computers://progress", ({ payload }) => {
			const job = page.adding;
			if (!job || payload.target !== job.target) return;
			if (!payload.done) job.now = payload.step;
			else if (!job.done.includes(payload.step)) job.done.push(payload.step);
		});
	}
</script>

<script lang="ts">
	import { onMount, tick } from "svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { Alert, Button, DropdownMenuItem, EmptyState, Spinner, StatusChip, toast } from "@codeatlasdev/ui";
	import { Check, Copy, Ellipsis, Pencil, Trash2 } from "@lucide/svelte";
	import Art from "#lib/art/Art.svelte";
	import { useNow } from "#lib/clock.svelte.ts";
	import { api, errText } from "#lib/api.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { confirmDialog, promptDialog } from "#lib/stores/ask.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { useHold } from "#lib/settings/hold.ts";
	import Group from "#lib/settings/Group.svelte";
	import LoadError from "#lib/settings/LoadError.svelte";
	import Row from "#lib/settings/Row.svelte";
	import CodeField from "#lib/components/pairing/CodeField.svelte";
	import ShortCode from "#lib/components/pairing/ShortCode.svelte";
	import { recognize } from "#lib/components/pairing/recognize.ts";
	import RowMore from "#lib/components/RowMore.svelte";
	import SshHosts from "./SshHosts.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { dateTime, relativeTime } from "#lib/i18n/fmt.ts";
	import ComputerMark from "#lib/computers/ComputerMark.svelte";
	import { load, retry } from "#lib/computers/actions.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { computerOf } from "#lib/computers/runOn.ts";
	import {
		ADD_STEPS,
		addFailure,
		factsLine,
		shownLink,
		stateView,
		stepWords,
		whyWords,
	} from "#lib/computers/view.ts";
	import type { Access, Computer } from "#lib/computers/types.ts";

	const clock = useNow(1000);

	let access = $state<Access[]>([]);
	let aliases = $state<string[]>([]);
	let copied = $state(false);

	const hold = useHold();
	onMount(() => {
		hearProgress();
		hold(
			Promise.all([
				load(),
				loadAccess(),
				invoke<string[]>("ssh_config_hosts").then((list) => (aliases = dedupeBy(list))),
			]),
		);
		const off = listen("computers://changed", () => void loadAccess());
		return () => void off.then((u) => u());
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
	const others = $derived(computers.list.filter((c) => !c.here));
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
		copied = false;
		page.share = await invoke<Share>("computer_share").catch((e) => {
			toast.error(errText(e));
			return null;
		});
	}

	async function stopSharing() {
		page.share = null;
		await invoke("computer_share_cancel").catch((e) => toast.error(errText(e)));
	}

	async function copy() {
		if (!share) return;
		await navigator.clipboard.writeText(share.code);
		copied = true;
	}

	const fail = (e: unknown) => toast.error(errText(e));

	async function rename(c: Computer) {
		const name = await promptDialog(m.computers_rename_title(), {
			value: c.name,
			confirmLabel: m.common_action_rename(),
		});
		if (!name || name === c.name) return;
		await invoke("computer_rename", { id: c.id, name }).catch(fail);
		await load();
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
		await invoke("computer_remove", { id: c.id }).catch(fail);
		await load();
	}

	async function revoke(a: Access) {
		const ok = await confirmDialog(m.computers_revoke_title({ name: a.name }), {
			description: m.computers_revoke_body({ name: a.name }),
			confirmLabel: m.computers_revoke(),
			destructive: true,
		});
		if (!ok) return;
		await invoke("computer_revoke", { id: a.id }).catch(fail);
		await loadAccess();
	}

	let field = $state<HTMLDivElement>();
	async function addHost(alias: string) {
		await tick();
		field?.scrollIntoView({ block: "center" });
		await add(alias);
	}
</script>

{#if computers.error}
	<LoadError what="computers" error={computers.error} />
{/if}

<Group title={m.computers_yours()}>
	{#each computers.list as c, i (c.id)}
		{@const state = stateView(c, clock.now)}
		{@const why = shownLink(c, clock.now) === "live" ? undefined : whyWords(c.why, c.name)}
		<div class="computer" data-setting={i === 0 ? "computers-list" : undefined}>
			<ComputerMark link={shownLink(c, clock.now)} agents={c.agents} />
			<div class="what">
				<div class="head">
					<span class="name" title={c.name}>{c.name}</span>
					{#if c.here}<span class="here">{m.computers_this_one()}</span>{/if}
				</div>
				<span class="facts">{factsLine(c)}</span>
				{#if why}<span class="why">{why}</span>{/if}
			</div>
			<div class="side">
				{#if !c.here}
					<StatusChip status={state.tone} label={state.label} />
					{#if shownLink(c, clock.now) === "away"}
						<Button size="sm" variant="outlined" onclick={() => retry(c.id)}>{m.computers_try_again()}</Button
						>
					{/if}
				{/if}
				<RowMore label={m.computers_more({ name: c.name })} class="computer-more">
					{#snippet icon()}<Ellipsis size={14} />{/snippet}
					<DropdownMenuItem onclick={() => void rename(c)}>
						{#snippet icon()}<Pencil />{/snippet}
						{m.common_action_rename()}
					</DropdownMenuItem>
					{#if !c.here}
						<DropdownMenuItem variant="destructive" onclick={() => void remove(c)}>
							{#snippet icon()}<Trash2 />{/snippet}
							{m.common_action_remove()}
						</DropdownMenuItem>
					{/if}
				</RowMore>
			</div>
		</div>
	{:else}
		{#if !computers.ready && !computers.error}
			<div class="computer"><Spinner size={14} /><span class="facts">{m.computers_reading()}</span></div>
		{/if}
	{/each}
</Group>

<Group title={m.computers_add_title()} description={m.computers_add_description()}>
	<div class="add" data-setting="computers-add" bind:this={field}>
		{#if computers.ready && !others.length && !adding}
			<EmptyState title={m.computers_alone()} sceneSize="sm">
				{#snippet art()}<Art scene="no-server" size="md" />{/snippet}
			</EmptyState>
		{/if}
		<form
			class="ask"
			onsubmit={(e) => {
				e.preventDefault();
				void add();
			}}
		>
			<CodeField
				where="computers"
				name="computer-target"
				label={m.pairing_field_label_ssh()}
				placeholder={m.pairing_field_placeholder_ssh()}
				bind:value={page.target}
				onsubmit={() => void add()}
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
</Group>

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
<Group title={m.computers_share_title()}>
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
	{:else}
		<Row
			id="computers-share"
			label={share ? m.computers_share_expired() : m.computers_share_label()}
			description={m.computers_share_warning()}
		>
			<Button size="sm" variant="outlined" onclick={() => void showCode()}>
				{share ? m.computers_share_new() : m.computers_share_show()}
			</Button>
		</Row>
	{/if}
</Group>

<Group title={m.computers_access_title()}>
	{#each access as a, i (a.id)}
		<Row
			id={i === 0 ? "computers-access" : undefined}
			label={a.name}
			description={m.computers_access_since({
				since: dateTime(a.since, { dateStyle: "medium" }),
				seen: relativeTime(a.last_seen, clock.now),
			})}
		>
			<Button size="sm" variant="outlined" tone="neutral" onclick={() => void revoke(a)}>
				{m.computers_revoke()}
			</Button>
		</Row>
	{:else}
		<Row
			id="computers-access"
			label={m.computers_access_none()}
			description={m.computers_access_none_hint()}
		/>
	{/each}
</Group>

<SshHosts onadd={(alias) => void addHost(alias)} />

<style>
	.computer {
		display: flex;
		align-items: center;
		gap: 14px;
		padding: 12px 16px;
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
	.here {
		flex: none;
		font-size: 10.5px;
		padding: 0 6px;
		line-height: 16px;
		border-radius: 8px;
		background: color-mix(in oklab, var(--ca-brand-main) 18%, transparent);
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
	.side {
		display: flex;
		align-items: center;
		gap: 8px;
		flex: none;
		/* A long state ("Fora do ar desde 14:02") stays on one line; the name gives way. */
		white-space: nowrap;
	}
	.side :global(.computer-more) {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.side :global(.computer-more:hover) {
		background: var(--ca-action-hover);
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
