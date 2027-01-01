<!-- A crewmate has one project: a row here, not a page of its own. Link one of the projects open in Atlas or type a
     folder / git URL, change it, or unlink it. -->
<script lang="ts">
	import { Button, TextField, toast } from "@codeatlasdev/ui";
	import { Folder, GitBranch } from "@lucide/svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import { checkProjectOn } from "#lib/crew/recruit/projectCheck.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { projectForServer, projectName, type CrewmateProjectRef } from "#lib/crew/projectRef.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, hostKey }: { crewmate: Crewmate; hostKey: string } = $props();

	const ideProjects = $derived(
		ws.doc.worktrees.map((w) => ({ id: w.id, name: w.name, path: w.path, branch: w.branch ?? "" })),
	);

	/** Changing: the picker shows although a project is linked. Without a project it is always showing. */
	let changing = $state(false);
	const picking = $derived(changing || !crewmate.project);
	let typed = $state("");
	let busy = $state<"link" | "unlink" | null>(null);
	let error = $state("");
	let connectGithub = $state(false);

	/** Send the project, with feedback: the row says it is working and what came of it. */
	async function save(project: CrewmateProjectRef | null) {
		busy = project ? "link" : "unlink";
		error = "";
		try {
			await crew.updateCrewmate(hostKey, crewmate.id, { project });
			toast.success(
				project
					? m.crew_settings_project_linked({ project: projectName(project) ?? "" })
					: m.crew_settings_project_unlinked(),
			);
			changing = false;
			typed = "";
		} catch (e) {
			error = errText(e);
		} finally {
			busy = null;
		}
	}

	async function linkProject(p: { id: string; name: string; path: string; branch: string }) {
		error = "";
		busy = "link";
		const origin = await invoke<{ url: string | null }>("project_git_info", { path: p.path })
			.then((i) => i.url)
			.catch(() => null);
		busy = null;
		const r = projectForServer(p, origin, hostKey);
		if (!r.ok) {
			error = r.error;
			return;
		}
		await save(r.project);
	}

	/** A typed folder or git URL is checked on the crew server first, so the refusal is here and not on its next task. */
	async function linkTyped() {
		if (busy || !typed.trim()) return;
		busy = "link";
		error = "";
		connectGithub = false;
		const r = await checkProjectOn(hostKey, typed);
		busy = null;
		if (!r.ok) {
			error = r.error;
			connectGithub = r.connectGithub === true;
			return;
		}
		await save(r.project);
	}

	const where = (p: NonNullable<Crewmate["project"]>) =>
		(p.url ?? p.path ?? p.name ?? "").replace(/^https:\/\/github\.com\/|\.git$/g, "");
</script>

<section class="card rows">
	<div class="row">
		<span class="auto-icon" aria-hidden="true">
			{#if crewmate.project?.kind === "path"}<Folder size={15} />{:else}<GitBranch size={15} />{/if}
		</span>
		<div class="row-text auto-text">
			<span class="row-label">{m.crew_settings_project_card_project()}</span>
			{#if crewmate.project}
				<span class="row-hint auto-prompt" title={crewmate.project.url ?? crewmate.project.path}>
					{where(crewmate.project)}{crewmate.project.branch ? ` · ${crewmate.project.branch}` : ""}
				</span>
			{:else}
				<span class="row-hint">{m.crew_settings_project_card_not_linked_pick_one_of()}</span>
			{/if}
		</div>
		{#if crewmate.project}
			<Button size="sm" variant="ghost" disabled={busy !== null} onclick={() => (changing = !changing)}>
				{changing ? m.common_action_cancel() : m.crew_settings_project_change()}
			</Button>
			<Button size="sm" variant="ghost" disabled={busy !== null} onclick={() => void save(null)}>
				{busy === "unlink" ? m.crew_settings_project_unlinking() : m.crew_settings_project_card_unlink()}
			</Button>
		{/if}
	</div>
	{#if picking}
		<div class="project-options">
			{#each ideProjects as p (p.id)}
				<button class="project-option" disabled={busy !== null} onclick={() => void linkProject(p)}>
					<GitBranch size={12} aria-hidden="true" />
					{p.name}
					{#if p.branch}<span class="muted">{p.branch}</span>{/if}
				</button>
			{:else}
				<p class="row-hint">{m.crew_settings_project_card_no_projects_open_in_atlas()}</p>
			{/each}
			<form
				class="typed"
				onsubmit={(e) => {
					e.preventDefault();
					void linkTyped();
				}}
			>
				<TextField
					label={m.crew_settings_project_typed()}
					placeholder={m.crew_recruit_placeholder_project()}
					bind:value={typed}
				/>
				<Button variant="outlined" size="sm" type="submit" disabled={busy !== null || !typed.trim()}>
					{busy === "link" ? m.crew_settings_project_linking() : m.crew_settings_project_link()}
				</Button>
			</form>
		</div>
	{/if}
	{#if error}
		<p class="error" role="alert">
			{error}
			{#if connectGithub}
				<Button size="sm" variant="ghost" onclick={() => (githubCrew.openIntegrations = true)}>
					{m.crew_recruit_connect_github()}
				</Button>
			{/if}
		</p>
	{/if}
</section>

<style>
	.project-options {
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding-bottom: 12px;
	}
	.project-option {
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 6px 8px;
		border: none;
		background: none;
		border-radius: 6px;
		text-align: left;
		font-size: 12.5px;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.project-option:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
	}
	.project-option:disabled {
		opacity: 0.5;
	}
	.muted {
		color: var(--ca-text-secondary);
		font-size: 11px;
	}
	.typed {
		display: flex;
		align-items: flex-end;
		gap: 8px;
		margin-top: 8px;
	}
	.typed :global(label) {
		flex: 1;
	}
	.error {
		margin: 0 0 12px;
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
</style>
