<!--
	Cloning inside "Add project": what to clone (an address or one of the person's GitHub repositories), where, and how it
	goes. A clone already there is offered instead of a second one.
-->
<script lang="ts">
	import { Button, Progress, Select, Spinner, TextField } from "@codeatlasdev/ui";
	import { Lock } from "@lucide/svelte";
	import { untrack } from "svelte";
	import { api, errText } from "#lib/api.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { m } from "#lib/i18n/m.ts";
	import {
		addCloned,
		canClone,
		clone,
		hostOf,
		listRepos,
		planClone,
		rememberedParent,
		type Place,
		type Plan,
		type Repo,
	} from "./clone.svelte.ts";
	import { cloneError, clonePhase } from "./cloneWords.ts";

	let {
		places,
		ready = $bindable(false),
		busy = $bindable(false),
		offered = $bindable(false),
		onclose,
	}: {
		/** The places a clone can go, this computer first; `off`: why it cannot be chosen now. */
		places: { place: Place; name: string; off?: boolean }[];
		onclose: () => void;
		/** A clone can start: the dialog's footer has the button. */
		ready?: boolean;
		busy?: boolean;
		/** A clone already there is offered: its own buttons say what to do. */
		offered?: boolean;
	} = $props();

	const draft = clone.draft;
	const place = $derived(places[Number(draft.at)]?.place ?? {});
	let plan = $state<Plan | null>(null);
	let problem = $state("");
	/** The place or the address cannot be cloned as it is: the button waits. */
	let refused = $state(false);
	let old = $state(false);
	let repos = $state<Repo[] | null>(null);
	let gh = $state<string>("");

	// Another place: its own folder, its own repositories.
	let placed: string | undefined;
	$effect(() => {
		const p = place;
		const key = hostOf(p) ?? "";
		untrack(() => {
			if ((placed !== undefined && placed !== key) || !draft.parent) draft.parent = rememberedParent(p);
			placed = key;
		});
		repos = null;
		gh = "";
		old = false;
		refused = false;
		canClone(p).then(
			(can) => {
				if (p !== place) return;
				old = !can;
				if (!can) return;
				// Nothing remembered: the folder beside the projects of that place, so one press clones.
				if (!untrack(() => draft.parent))
					planClone(p, { source: "" }).then(
						(d) => p === place && !draft.parent && (draft.parent = d.parent),
						(e) => p === place && ((problem = errText(e)), (refused = true)),
					);
				listRepos(p).then(
					(r) => p === place && ((repos = r.repos), (gh = r.state)),
					() => p === place && ((repos = []), (gh = "error")),
				);
			},
			(e) => p === place && ((problem = errText(e)), (refused = true)),
		);
	});

	const typed = () => ({
		source: draft.source.trim(),
		parent: draft.parent.trim(),
		name: draft.name.trim(),
	});

	// The plan follows what is typed: where it would go, and whether it is already there. It stays while another folder
	// is typed (nothing under the button blinks); starting asks again.
	let planned = "";
	$effect(() => {
		const p = place;
		const args = typed();
		const what = `${hostOf(p)} ${args.source}`;
		if (what !== planned || !args.source) plan = null;
		planned = what;
		if (!args.source || old) return;
		problem = "";
		refused = false;
		let stale = false;
		const wait = setTimeout(() => {
			planClone(p, args).then(
				(next) => !stale && (plan = next),
				(e) => !stale && ((problem = errText(e)), (refused = true)),
			);
		}, 250);
		return () => {
			stale = true;
			clearTimeout(wait);
		};
	});

	$effect(() => {
		offered = !!plan?.existing.length;
		// On at once: starting asks for the plan again, so nothing waits for the one being read.
		ready = !clone.job && !old && !!draft.source.trim() && !offered && !refused && !plan?.taken;
	});

	const matches = $derived.by(() => {
		const q = draft.source.trim().toLowerCase();
		if (!repos || repos.some((r) => r.url === draft.source.trim())) return [];
		return dedupeBy(repos, (r) => r.name)
			.filter((r) => r.name.toLowerCase().includes(q))
			.slice(0, 50);
	});

	async function browse() {
		const dir = await api.pickPath({ directory: true, title: m.clone_folder_label() });
		if (typeof dir === "string") draft.parent = dir;
	}

	async function run(start: boolean, existing?: string) {
		if (busy) return;
		busy = true;
		problem = "";
		try {
			if (existing) {
				await addCloned(place, existing);
				onclose();
			} else if (start) {
				const next = await planClone(place, typed());
				plan = next;
				if (!next.taken) await clone.start(place, next, typed().source);
			}
		} catch (e) {
			problem = errText(e);
		} finally {
			busy = false;
		}
	}
</script>

{#if clone.job}
	<div class="running" role="status">
		<p class="what"><b translate="no">{clone.job.name}</b> <span class="path">{clone.job.dest}</span></p>
		<Progress
			value={clone.job.percent ?? 0}
			indeterminate={clone.job.percent === undefined}
			label={clonePhase(clone.job.phase)}
			size="sm"
		/>
		<p class="hint">
			{clonePhase(clone.job.phase)}{clone.job.percent === undefined ? "" : ` ${clone.job.percent}%`}
		</p>
		<p class="hint">{m.clone_keeps_going()}</p>
	</div>
{:else}
	<form
		id="clone-repository"
		onsubmit={(e) => {
			e.preventDefault();
			if (ready && !plan?.existing.length) void run(true);
		}}
	>
		{#if places.length > 1}
			<Select
				label={m.clone_where_label()}
				bind:value={draft.at}
				options={places.map((p, i) => ({ value: String(i), label: p.name, disabled: p.off }))}
			/>
		{/if}
		{#if old}
			<p class="failed" role="alert">{m.clone_too_old()}</p>
		{:else}
			<TextField label={m.clone_folder_label()} bind:value={draft.parent}>
				{#snippet trailing()}
					{#if !place.computer && !place.host}
						<Button size="sm" variant="ghost" onclick={() => void browse()}>{m.clone_browse()}</Button>
					{/if}
				{/snippet}
			</TextField>
			<TextField
				label={m.clone_source_label()}
				placeholder={gh === "ok" ? m.clone_source_search() : "git@github.com:owner/repo.git"}
				bind:value={draft.source}
				autocomplete="off"
				spellcheck="false"
			/>
			<div class="repos">
				{#if repos === null}
					<div class="reading hint"><Spinner size={12} /> {m.clone_repos_loading()}</div>
				{:else if matches.length}
					<ul aria-label={m.clone_repos_label()}>
						{#each matches as r (r.name)}
							<li>
								<button type="button" onclick={() => (draft.source = r.url)} title={r.description ?? r.name}>
									<span translate="no">{r.name}</span>
									{#if r.private}<Lock size={11} aria-label={m.clone_repo_private()} />{/if}
									{#if r.description}<small>{r.description}</small>{/if}
								</button>
							</li>
						{/each}
					</ul>
				{:else if gh === "signed_out" || gh === "no_gh"}
					<p class="hint">{gh === "no_gh" ? m.clone_gh_missing() : m.clone_gh_signed_out()}</p>
				{:else if gh === "error"}
					<p class="hint">{m.clone_gh_failed()}</p>
				{/if}
			</div>
			{#if plan}
				<TextField label={m.clone_name_label()} placeholder={plan.name} bind:value={draft.name} />
				{#if plan.existing.length}
					<div class="found" role="status">
						<p>{m.clone_already({ path: plan.existing[0]! })}</p>
						<div class="row">
							<Button disabled={busy} onclick={() => void run(false, plan!.existing[0])}>
								{m.clone_add_existing()}
							</Button>
							{#if !plan.taken}
								<Button variant="ghost" disabled={busy} onclick={() => void run(true)}>
									{m.clone_again()}
								</Button>
							{/if}
						</div>
					</div>
				{:else if plan.taken}
					<p class="failed" role="alert">{cloneError("clone.exists", plan.dest)}</p>
				{:else}
					<p class="hint">{m.clone_will_create()} <span class="path">{plan.dest}</span></p>
				{/if}
			{/if}
		{/if}
		{#if problem || clone.failed}<p class="failed" role="alert">{problem || clone.failed}</p>{/if}
	</form>
{/if}

<style>
	form,
	.running {
		display: flex;
		flex-direction: column;
		gap: 10px;
		min-width: 0;
	}
	p {
		margin: 0;
	}
	.row {
		display: flex;
		align-items: flex-end;
		gap: 8px;
	}
	/* As tall as a full list, which is what most people have: nothing moves when it arrives. */
	.reading {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 8px;
		height: 160px;
	}
	.repos:empty {
		display: none;
	}
	ul {
		box-sizing: border-box;
		max-height: 160px;
		list-style: none;
		margin: 0;
		padding: 2px;
		overflow: auto;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
	}
	li button {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		min-height: 28px;
		padding: 0 8px;
		border: 0;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		text-align: left;
	}
	li button:hover {
		background: var(--ca-action-hover);
	}
	li span {
		flex: none;
	}
	small {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	.hint {
		color: var(--ca-text-secondary);
		font-size: 12.5px;
	}
	.path {
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
		overflow-wrap: anywhere;
	}
	.failed {
		color: var(--ca-semantic-error);
		font-size: 12.5px;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.found {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
		font-size: 12.5px;
		overflow-wrap: anywhere;
	}
</style>
