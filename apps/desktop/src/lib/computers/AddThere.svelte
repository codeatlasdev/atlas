<!-- Pick the folder of the project on another computer (`computer_folders`), then add it there. -->
<script lang="ts">
	import { Button, Dialog, Spinner } from "@codeatlasdev/ui";
	import { ChevronUp, Folder, FolderGit2 } from "@lucide/svelte";
	import { invoke } from "@tauri-apps/api/core";
	import type { ProjectView } from "#lib/api.ts";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { choose, confirmSame } from "./actions.ts";
	import { computers } from "./computers.svelte.ts";
	import { choiceKey, sameKey } from "./runOn.ts";
	import type { Folder as Entry } from "./types.ts";

	const asked = $derived(computers.addThere);
	const target = $derived(computers.list.find((c) => c.id === asked?.computer));

	let path = $state<string>();
	let entries = $state<Entry[] | null>(null);
	let failed = $state("");
	let adding = $state(false);

	$effect(() => {
		const id = asked?.computer;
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

	function close() {
		computers.addThere = null;
		path = undefined;
		adding = false;
	}

	async function add(folder: Entry) {
		const { computer: id, from: source } = asked!;
		adding = true;
		try {
			const made = await invoke<ProjectView>("projects_add_on", { id, path: folder.path });
			await store.refresh();
			const from = store.projects.find((p) => p.id === source);
			if (from) {
				if (!from.remote) await confirmSame(sameKey(from, id), made.id);
				await choose(choiceKey(from), id);
			}
			close();
		} catch (e) {
			failed = errText(e);
			adding = false;
		}
	}
</script>

<Dialog
	open={!!asked}
	onOpenChange={(o) => !o && close()}
	title={m.computers_add_there_title({ name: target?.name ?? "" })}
	description={m.computers_add_there_description()}
	size="md"
>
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
		<p class="none">{m.computers_add_there_empty()}</p>
	{:else}
		<ul>
			{#each entries as f (f.path)}
				<li>
					<button class="open" onclick={() => (path = f.path)} title={f.path}>
						{#if f.git}<FolderGit2 size={14} />{:else}<Folder size={14} />{/if}
						<span>{f.name}</span>
					</button>
					<Button size="sm" variant={f.git ? "filled" : "outlined"} disabled={adding} onclick={() => add(f)}>
						{m.computers_add_there_add()}
					</Button>
				</li>
			{/each}
		</ul>
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={close}>{m.common_action_cancel()}</Button>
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
		height: 26px;
		padding: 0 6px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.open:hover {
		background: var(--ca-action-hover);
	}
	.open span {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.failed {
		color: var(--ca-semantic-error);
		font-size: 12px;
		white-space: pre-wrap;
	}
	.none {
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.wait {
		display: grid;
		place-items: center;
		padding: 24px;
	}
</style>
