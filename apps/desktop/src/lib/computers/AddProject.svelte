<!--
	The one "Add project" dialog for a project that is not surely here: on which computer or saved SSH host, then the
	folder. A computer lists its folders (`computer_folders`); a host takes the folder's path.
-->
<script lang="ts">
	import { Button, Dialog, Spinner, TextField } from "@codeatlasdev/ui";
	import {
		ChevronRight,
		ChevronUp,
		Folder,
		FolderGit2,
		GitBranch,
		Laptop,
		Monitor,
		Terminal,
	} from "@lucide/svelte";
	import { invoke } from "@tauri-apps/api/core";
	import type { ProjectView } from "#lib/api.ts";
	import { errText } from "#lib/api.ts";
	import { addFromDisk } from "#lib/components/sidebar/projects.ts";
	import { m } from "#lib/i18n/m.ts";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { choose, confirmSame } from "./actions.ts";
	import { clone } from "./clone.svelte.ts";
	import CloneProject from "./CloneProject.svelte";
	import { computers } from "./computers.svelte.ts";
	import { choiceKey, sameKey } from "./runOn.ts";
	import { ssh } from "./sshHosts.svelte.ts";
	import type { Folder as Entry } from "./types.ts";
	import { shownLink } from "./view.ts";

	const asked = $derived(computers.addThere);
	/** What was chosen here, when the question did not come with the computer. */
	let picked = $state<{ computer?: string; host?: string }>({});
	const computer = $derived(asked?.computer ?? picked.computer);
	const host = $derived(picked.host);
	const target = $derived(computers.list.find((c) => c.id === computer));
	const others = $derived(computers.list.filter((c) => !c.here));
	const hosts = $derived(ssh.saved.filter((a) => !computers.list.some((c) => c.ssh === a)));
	/** Cloning was chosen, asked for from outside, or one is running. */
	let cloneChosen = $state(false);
	let cloneReady = $state(false);
	let cloneBusy = $state(false);
	let cloneOffered = $state(false);
	const cloning = $derived(cloneChosen || !!asked?.clone || (!!clone.job && !asked?.computer));
	const asking = $derived(!computer && !host && !cloning);
	const places = $derived([
		{ place: {}, name: m.computers_this_one() },
		...others.map((c) => ({
			place: { computer: c.id },
			name: c.name,
			off: shownLink(c, Date.now()) !== "live",
		})),
		...hosts.map((h) => ({ place: { host: h }, name: h })),
	]);

	let path = $state<string>();
	let entries = $state<Entry[] | null>(null);
	let typed = $state("");
	let failed = $state("");
	let adding = $state(false);

	$effect(() => {
		const id = asked && computer;
		const at = path;
		if (!id) return;
		entries = null;
		failed = "";
		invoke<Entry[]>("computer_folders", at === undefined ? { id } : { id, path: at }).then(
			(list) => (entries = list),
			(e) => (failed = errText(e)),
		);
	});

	const up = $derived(path?.replace(/\/[^/]+\/?$/, "") || undefined);

	function back() {
		picked = {};
		cloneChosen = false;
		if (computers.addThere?.clone) computers.addThere = { from: computers.addThere.from };
		path = undefined;
		failed = "";
	}

	function close() {
		computers.addThere = null;
		typed = "";
		adding = false;
		back();
	}

	async function here() {
		close();
		await addFromDisk();
	}

	async function add(folder: Entry) {
		const source = asked!.from;
		const id = computer!;
		adding = true;
		try {
			const made = await invoke<ProjectView>("projects_add_on", { id, path: folder.path });
			await store.refresh();
			const from = store.projects.find((p) => p.id === source);
			if (from) {
				if (!from.key) await confirmSame(sameKey(from, id), made.id);
				await choose(choiceKey(from), id);
			}
			close();
		} catch (e) {
			failed = errText(e);
			adding = false;
		}
	}

	async function addOnHost(e: SubmitEvent) {
		e.preventDefault();
		if (adding || !typed.trim()) return;
		adding = true;
		failed = "";
		try {
			await invoke("projects_add_remote", { alias: host, root: typed.trim() });
			await store.refresh();
			marked("added").success(m.settings_agents_ssh_project_added());
			close();
		} catch (err) {
			failed = errText(err);
			adding = false;
		}
	}
</script>

{#snippet place(name: string, Icon: typeof Laptop, pick: () => void, off?: string)}
	<li>
		<button class="open" disabled={!!off} onclick={pick} title={name}>
			<Icon size={14} />
			<span translate="no">{name}</span>
			{#if off}<small>{off}</small>{/if}
			<ChevronRight size={14} />
		</button>
	</li>
{/snippet}

<Dialog
	open={!!asked}
	onOpenChange={(o) => !o && close()}
	title={asking
		? m.sidebar_projects_add_title()
		: cloning
			? m.clone_title()
			: m.computers_add_there_title({ name: host ?? target?.name ?? "" })}
	description={asking
		? m.clone_or_open()
		: cloning
			? m.clone_description()
			: host
				? m.settings_agents_ssh_remote_project_description()
				: m.computers_add_there_description()}
	size="md"
	placement={cloning ? "top" : "center"}
>
	{#if cloning}
		<CloneProject
			{places}
			onclose={close}
			bind:ready={cloneReady}
			bind:busy={cloneBusy}
			bind:offered={cloneOffered}
		/>
	{:else if asking}
		<ul>
			{@render place(m.clone_title(), GitBranch, () => (cloneChosen = true))}
			{@render place(m.computers_this_one(), Laptop, () => void here())}
			{#each others as c (c.id)}
				{@render place(
					c.name,
					Monitor,
					() => (picked = { computer: c.id }),
					shownLink(c, Date.now()) === "live" ? undefined : m.computers_add_where_away(),
				)}
			{/each}
			{#each hosts as h (h)}
				{@render place(h, Terminal, () => (picked = { host: h }))}
			{/each}
		</ul>
	{:else if host}
		<form id="add-on-host" onsubmit={addOnHost}>
			<!-- i18n-ignore: an example path, not prose -->
			<TextField
				label={m.settings_agents_ssh_project_folder()}
				placeholder="/home/you/project"
				bind:value={typed}
			/>
			<p class="hint">{m.settings_agents_ssh_project_folder_description()}</p>
		</form>
		{#if failed}<p class="failed" role="alert">{failed}</p>{/if}
	{:else}
		<div class="bar">
			<Button size="sm" variant="ghost" disabled={path === undefined} onclick={() => (path = up)}>
				{#snippet leading()}<ChevronUp size={13} />{/snippet}
				{m.computers_add_there_up()}
			</Button>
			<span class="path ca-selectable">{path ?? ""}</span>
		</div>
		{#if failed}<p class="failed" role="alert">{failed}</p>{/if}
		{#if entries === null}
			{#if !failed}<div class="wait"><Spinner size={16} /></div>{/if}
		{:else if !entries.length}
			<p class="hint">{m.computers_add_there_empty()}</p>
		{:else}
			<ul>
				{#each entries as f (f.path)}
					<li>
						<button class="open" onclick={() => (path = f.path)} title={f.path}>
							{#if f.git}<FolderGit2 size={14} />{:else}<Folder size={14} />{/if}
							<span>{f.name}</span>
						</button>
						<Button
							size="sm"
							variant={f.git ? "filled" : "outlined"}
							disabled={adding}
							onclick={() => add(f)}
						>
							{m.computers_add_there_add()}
						</Button>
					</li>
				{/each}
			</ul>
		{/if}
	{/if}
	{#snippet actions()}
		{#if !asking && !asked?.computer && !clone.job}
			<Button variant="ghost" onclick={back}>{m.common_action_back()}</Button>
		{/if}
		{#if !cloning}
			<Button variant="ghost" onclick={close}>{m.common_action_cancel()}</Button>
		{:else if clone.job}
			<Button variant="ghost" tone="danger" onclick={() => void clone.cancel()}>{m.clone_cancel()}</Button>
		{/if}
		{#if cloning && !clone.job && !cloneOffered}
			<Button type="submit" form="clone-repository" disabled={!cloneReady} loading={cloneBusy}>
				{m.clone_start()}
			</Button>
		{/if}
		{#if host}
			<Button type="submit" form="add-on-host" disabled={adding || !typed.trim()}>
				{m.settings_agents_ssh_add_project()}
			</Button>
		{/if}
	{/snippet}
</Dialog>

<style>
	.bar {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
	}
	.path {
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	ul {
		list-style: none;
		margin: 8px 0 0;
		padding: 0;
		max-height: 300px;
		overflow: auto;
	}
	li {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 3px 0;
	}
	.open {
		display: flex;
		align-items: center;
		gap: 8px;
		flex: 1;
		min-width: 0;
		height: 30px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.open:hover:not(:disabled) {
		background: var(--ca-action-hover);
	}
	.open:disabled {
		color: var(--ca-text-disabled);
	}
	.open span {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.open :global(svg) {
		flex: none;
	}
	form {
		margin-top: 4px;
	}
	.failed {
		color: var(--ca-semantic-error);
		font-size: 12px;
		white-space: pre-wrap;
	}
	.hint {
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.wait {
		display: grid;
		place-items: center;
		padding: 24px;
	}
</style>
