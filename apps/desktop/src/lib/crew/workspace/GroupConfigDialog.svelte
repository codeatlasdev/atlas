<script lang="ts">
	import { onDestroy } from "svelte";
	import { draftOf, keepDraft } from "#lib/crew/formDraft.ts";
	/**
	 * What a crew group carries for its members (#805): the instructions every member reads before its role, the
	 * secrets every member's agent gets (names only: hostd never sends a value back), and the defaults a crewmate
	 * created in the group starts from. Instructions and defaults are saved with the button, a secret on its own
	 * row. Existing members keep their own settings: the defaults only apply to a crewmate created later.
	 */
	import { Button, Dialog, Select, TextField, toast, TextArea } from "@codeatlasdev/ui";
	import { Trash2 } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import { BUILTIN_AGENTS } from "#lib/agentRegistry.ts";
	import { discardGuard } from "#lib/discardGuard.ts";
	import { fromWire, toWire } from "#lib/crew/permissionMode.ts";
	import type { CrewGroup, GroupDefaults } from "#lib/crew/groups.ts";
	import {
		GROUP_AUTHORS,
		MAX_GROUP_INSTRUCTIONS,
		deleteGroupSecret,
		groupInstructions,
		groupSecretNames,
		isSecretName,
		setGroupDefaults,
		setGroupInstructions,
		setGroupSecret,
	} from "#lib/crew/groupConfig.ts";
	import SecretsPanel from "#lib/crew/SecretsPanel.svelte";
	import { groupSecrets, type SecretRow } from "#lib/crew/secrets.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		open = $bindable(false),
		hostKey,
		group,
	}: { open?: boolean; hostKey: string; group: CrewGroup } = $props();

	let instructions = $state("");
	let savedInstructions = $state("");
	let names = $state<string[]>([]);
	// The secrets with their delivery, from a server that has leases; `null` from one that has not (names only).
	let secrets = $state<SecretRow[] | null>(null);
	let newName = $state("");
	let newValue = $state("");
	let mode = $state<string>("");
	let engineKind = $state<string>("");
	let model = $state("");
	let authors = $state("");
	let busy = $state(false);
	// The repositories the group's members may use; none: any. Saved with the button, normalized by hostd.
	let repos = $state<string[]>([]);
	let newRepo = $state("");
	const reposChanged = $derived(repos.join("\n") !== group.projects.join("\n"));

	const authorKinds = GROUP_AUTHORS.join(", ");
	const authorList = $derived(
		authors
			.split(/[\s,]+/)
			.map((a) => a.trim())
			.filter(Boolean),
	);
	const authorsOk = $derived(authorList.every((a) => (GROUP_AUTHORS as readonly string[]).includes(a)));
	const nameOk = $derived(isSecretName(newName.trim()));

	const defaultsNow = () => JSON.stringify([mode, engineKind, model, authors]);
	let savedDefaults = "";

	function fromDefaults(d: GroupDefaults) {
		mode = d.mode ?? "";
		engineKind = d.engine?.kind ?? "";
		model = d.engine?.model ?? "";
		authors = (d.authors ?? []).join(", ");
		savedDefaults = defaultsNow();
	}

	const dirty = () =>
		instructions !== savedInstructions ||
		reposChanged ||
		!!(newRepo.trim() || newName.trim() || newValue) ||
		defaultsNow() !== savedDefaults;

	/** What was not saved when the dialog's screen was left while it was open; closing it forgets. */
	interface Draft {
		instructions?: string;
		repos?: string[];
		newRepo: string;
		newName: string;
		newValue: string;
		defaults?: string;
	}
	const draftKey = () => `group:${hostKey}:${group.id}`;
	let closed = false;
	const dismiss = discardGuard(dirty, (v) => {
		closed = !v;
		if (!v) keepDraft(draftKey(), undefined);
		open = v;
	});
	onDestroy(() => {
		if (closed || !open) return;
		keepDraft(
			draftKey(),
			dirty()
				? ({
						instructions: instructions !== savedInstructions ? instructions : undefined,
						repos: reposChanged ? $state.snapshot(repos) : undefined,
						newRepo,
						newName,
						newValue,
						defaults: defaultsNow() !== savedDefaults ? defaultsNow() : undefined,
					} satisfies Draft)
				: undefined,
		);
	});

	async function load() {
		try {
			savedInstructions = instructions = await groupInstructions(hostKey, group.id);
			await loadSecrets();
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function loadSecrets() {
		names = await groupSecretNames(hostKey, group.id);
		secrets = await groupSecrets(hostKey, group.id);
	}

	// Every open starts from what hostd has now.
	let wasOpen = false;
	$effect(() => {
		if (open && !wasOpen) {
			fromDefaults(group.defaults);
			repos = [...group.projects];
			newRepo = "";
			const was = draftOf<Draft>(draftKey());
			if (was) {
				({ newRepo, newName, newValue } = was);
				if (was.repos) repos = [...was.repos];
				if (was.defaults) [mode, engineKind, model, authors] = JSON.parse(was.defaults);
			}
			void load().then(() => {
				if (was?.instructions !== undefined) instructions = was.instructions;
			});
		}
		wasOpen = open;
	});

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	function addRepo() {
		const url = newRepo.trim();
		if (!url) return;
		if (!repos.includes(url)) repos = [...repos, url];
		newRepo = "";
	}

	const saveRepos = () => run(() => crew.setGroupProjects(hostKey, group.id, repos));

	const saveInstructions = () =>
		run(async () => {
			await setGroupInstructions(hostKey, group.id, instructions);
			savedInstructions = instructions;
		});

	const addSecret = () =>
		run(async () => {
			await setGroupSecret(hostKey, group.id, newName.trim(), newValue);
			newName = "";
			newValue = "";
			names = await groupSecretNames(hostKey, group.id);
		});

	const removeSecret = (name: string) =>
		run(async () => {
			const ok = await confirmDialog(m.crew_group_config_secret_remove_confirm({ name }), {
				confirmLabel: m.common_action_remove(),
				destructive: true,
			});
			if (!ok) return;
			await deleteGroupSecret(hostKey, group.id, name);
			names = await groupSecretNames(hostKey, group.id);
		});

	const saveDefaults = () =>
		run(async () => {
			const d: GroupDefaults = {};
			const picked = fromWire(mode);
			if (picked) d.mode = toWire(picked, crew.policyOf(hostKey));
			if (engineKind) d.engine = { kind: engineKind, ...(model.trim() ? { model: model.trim() } : {}) };
			if (authorList.length) d.authors = authorList;
			await setGroupDefaults(hostKey, group.id, d);
			savedDefaults = defaultsNow();
		});
</script>

<Dialog
	bind:open={() => open, dismiss.set}
	title={m.crew_group_config_title({ name: group.name })}
	class="group-config"
>
	<div class="body">
		<section>
			<h4>{m.crew_group_config_instructions()}</h4>
			<p class="hint">{m.crew_group_config_instructions_hint()}</p>
			<TextArea
				rows={8}
				maxlength={MAX_GROUP_INSTRUCTIONS}
				aria-label={m.crew_group_config_instructions()}
				bind:value={instructions}
			/>
			<div class="actions">
				<span class="hint">
					{m.crew_group_config_instructions_count({
						count: instructions.length,
						max: MAX_GROUP_INSTRUCTIONS,
					})}
				</span>
				<Button
					variant="outlined"
					size="sm"
					onclick={saveInstructions}
					disabled={busy || instructions === savedInstructions}
				>
					{m.common_action_save()}
				</Button>
			</div>
		</section>

		<section>
			<h4>{m.crew_org_group_repos()}</h4>
			<p class="hint">{m.crew_org_group_repos_hint()}</p>
			{#each repos as repo (repo)}
				<div class="secret">
					<code>{repo}</code>
					<button
						class="icon"
						aria-label={m.crew_org_group_repo_remove({ repo })}
						title={m.crew_org_group_repo_remove({ repo })}
						onclick={() => (repos = repos.filter((r) => r !== repo))}
					>
						<Trash2 size={13} />
					</button>
				</div>
			{:else}
				<p class="hint">{m.crew_org_group_repos_any()}</p>
			{/each}
			<form
				class="add repo-add"
				onsubmit={(e) => {
					e.preventDefault();
					addRepo();
				}}
			>
				<TextField
					placeholder={m.crew_org_group_repo_placeholder()}
					autocomplete="off"
					bind:value={newRepo}
					aria-label={m.crew_org_group_repo_placeholder()}
				/>
				<Button variant="outlined" size="sm" type="submit" disabled={busy || !newRepo.trim()}
					>{m.common_action_add()}</Button
				>
			</form>
			<div class="actions">
				<span class="hint"></span>
				<Button variant="outlined" size="sm" onclick={saveRepos} disabled={busy || !reposChanged}>
					{m.common_action_save()}
				</Button>
			</div>
		</section>

		<section>
			<h4>{m.crew_group_config_defaults()}</h4>
			<p class="hint">{m.crew_group_config_defaults_hint()}</p>
			<div class="row">
				<span>{m.crew_permission_settings_mode()}</span>
				<Select
					size="sm"
					width="220px"
					hideLabel
					label={m.crew_permission_settings_mode()}
					bind:value={mode}
					options={[
						{ value: "", label: m.crew_group_config_default_none() },
						{ value: "ask", label: m.crew_permission_mode_ask() },
						{ value: "edits", label: m.crew_permission_mode_edits() },
						{ value: "bypass", label: m.crew_permission_mode_bypass() },
					]}
				/>
			</div>
			<div class="row">
				<span>{m.crew_group_config_engine()}</span>
				<Select
					size="sm"
					width="220px"
					hideLabel
					label={m.crew_group_config_engine()}
					bind:value={engineKind}
					options={[
						{ value: "", label: m.crew_group_config_default_none() },
						...BUILTIN_AGENTS.map((a) => ({ value: a.id, label: a.label })),
					]}
				/>
			</div>
			<label class="row">
				<span>{m.crew_group_config_model()}</span>
				<TextField
					class="compact"
					size="sm"
					width="220px"
					aria-label={m.crew_group_config_model()}
					bind:value={model}
					disabled={!engineKind}
					autocomplete="off"
				/>
			</label>
			<label class="row">
				<span>{m.crew_group_config_authors()}</span>
				<input
					class="atlas-field compact"
					bind:value={authors}
					placeholder={authorKinds}
					aria-invalid={!authorsOk}
					autocomplete="off"
				/>
			</label>
			<div class="actions">
				<span class="hint"></span>
				<Button variant="outlined" size="sm" onclick={saveDefaults} disabled={busy || !authorsOk}>
					{m.common_action_save()}
				</Button>
			</div>
		</section>

		<section>
			<h4>{m.crew_group_config_secrets()}</h4>
			{#if secrets}
				<SecretsPanel {hostKey} owner={{ group: group.id }} rows={secrets} onchange={loadSecrets} />
			{:else}
				<p class="hint">{m.crew_group_config_secrets_hint()}</p>
				{#each names as name (name)}
					<div class="secret">
						<code>{name}</code>
						<button
							class="icon"
							aria-label={m.crew_group_config_secret_remove({ name })}
							title={m.crew_group_config_secret_remove({ name })}
							onclick={() => void removeSecret(name)}
						>
							<Trash2 size={13} />
						</button>
					</div>
				{:else}
					<p class="hint">{m.crew_group_config_secrets_none()}</p>
				{/each}
				<div class="add">
					<TextField
						placeholder={m.crew_group_config_secret_name()}
						autocomplete="off"
						bind:value={newName}
						aria-label={m.crew_group_config_secret_name()}
					/>
					<TextField
						type="password"
						autocomplete="off"
						placeholder={m.crew_group_config_secret_value()}
						bind:value={newValue}
						aria-label={m.crew_group_config_secret_value()}
					/>
					<Button variant="outlined" size="sm" onclick={addSecret} disabled={busy || !nameOk || !newValue}>
						{m.crew_group_config_secret_set()}
					</Button>
				</div>
			{/if}
		</section>
	</div>
</Dialog>

<style>
	.body {
		display: flex;
		flex-direction: column;
		gap: 22px;
		/* The dialog is 480 px wide (kit `md`): a fixed 560 px body ran 100 px past its right edge. */
		width: 100%;
		max-width: 560px;
		box-sizing: border-box;
		padding: 2px 4px;
	}
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h4 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-secondary);
	}
	.compact {
		width: 220px;
		flex: none;
	}
	.row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		font-size: 13px;
	}
	.actions {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
	}
	.secret {
		display: flex;
		align-items: center;
		justify-content: space-between;
		font-size: 12.5px;
	}
	.add {
		display: grid;
		grid-template-columns: 1fr 1fr auto;
		gap: 8px;
		align-items: center;
	}
	.repo-add {
		grid-template-columns: 1fr auto;
	}
	.icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 22px;
		height: 22px;
		border: none;
		border-radius: 6px;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.icon:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
