<script lang="ts">
	/**
	 * GithubAbilities — what one crew server's GitHub connection lets its crewmates do (hostd's `can`), and for each
	 * thing that does not work yet, the reason once with the one action that fixes it.
	 */
	import { Check, X } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { api } from "#lib/api.ts";
	import {
		GITHUB_CAPABILITIES,
		githubCrew,
		type GithubAbility,
		type GithubCapability,
		type ServerGithubStatus,
	} from "#lib/crew/githubCrew.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, status, onclose }: { hostKey: string; status: ServerGithubStatus; onclose: () => void } =
		$props();

	const LABEL: Record<GithubCapability, () => string> = {
		clone: m.crew_workspace_integrations_github_skill_clone,
		open_prs: m.crew_workspace_integrations_github_skill_open_prs,
		comment_prs: m.crew_workspace_integrations_github_skill_comment_prs,
		ci_status: m.crew_workspace_integrations_github_skill_ci_status,
	};

	/** The reason goes on the first row it stops: said once, beside what does not work. */
	const reasons = $derived.by(() => {
		const said = new Set<string>();
		const out: Partial<Record<GithubCapability, GithubAbility>> = {};
		for (const capability of GITHUB_CAPABILITIES) {
			const a = status.can?.[capability];
			if (!a || a.ok) continue;
			const key = `${a.why} ${a.repo ?? ""}`;
			if (said.has(key)) continue;
			said.add(key);
			out[capability] = a;
		}
		return out;
	});

	function sentence({ why, repo = "" }: GithubAbility): string {
		switch (why) {
			case "not_connected":
				return m.crew_workspace_integrations_github_why_not_connected();
			case "scope":
				return m.crew_workspace_integrations_github_why_scope();
			case "org_approval":
				return m.crew_workspace_integrations_github_why_org_approval({ repo });
			case "sso":
				return m.crew_workspace_integrations_github_why_sso({ repo });
			case "no_access":
				return m.crew_workspace_integrations_github_why_no_access({ repo });
			case "read_only":
				return m.crew_workspace_integrations_github_why_read_only({ repo });
			case "app_not_installed":
				return repo
					? m.crew_workspace_integrations_github_why_app_not_installed({ repo })
					: m.crew_workspace_integrations_github_why_app_nowhere();
			case "app_permission":
				return m.crew_workspace_integrations_github_why_app_permission();
			case "isolated":
				return m.crew_workspace_integrations_github_why_isolated();
			case "gh_missing":
				return m.crew_workspace_integrations_github_why_gh_missing();
			default:
				return m.crew_workspace_integrations_github_why_unreachable();
		}
	}

	/** The server's settings, where its GitHub App is made. */
	function serverSettings() {
		onclose();
		crewNav.openSettings({ hostKey, section: "integrations" });
	}

	/** The button of a reason; `null` when the row's own Connect already is it. */
	function fix({ why, url }: GithubAbility): { label: string; run: () => void } | null {
		const open = (label: string) => (url ? { label, run: () => void api.openUrl(url) } : null);
		switch (why) {
			case "scope":
				return {
					label: m.crew_workspace_integrations_github_fix_reconnect(),
					run: () => void githubCrew.startLogin(hostKey),
				};
			case "org_approval":
				return open(m.crew_workspace_integrations_github_fix_org_approval());
			case "sso":
				return open(m.crew_workspace_integrations_github_fix_sso());
			case "no_access":
			case "read_only":
				return open(m.crew_workspace_integrations_github_fix_repo());
			case "app_not_installed":
				return open(m.crew_workspace_integrations_github_fix_install());
			case "gh_missing":
				return open(m.crew_workspace_integrations_github_fix_gh());
			case "app_permission":
				return open(m.crew_workspace_integrations_github_fix_permission());
			case "isolated":
				return { label: m.crew_workspace_integrations_github_fix_create_app(), run: serverSettings };
			default:
				return null;
		}
	}
</script>

{#if !status.can}
	<p class="gh-note">{m.crew_workspace_integrations_github_old_server()}</p>
{:else}
	<ul class="gh-can">
		{#each GITHUB_CAPABILITIES as capability (capability)}
			{@const ok = status.can[capability]?.ok === true}
			{@const problem = reasons[capability]}
			{@const action = problem && fix(problem)}
			<li class:off={!ok}>
				<span
					class="mark"
					role="img"
					aria-label={ok
						? m.crew_workspace_integrations_github_yes()
						: m.crew_workspace_integrations_github_no()}
				>
					{#if ok}<Check size={13} />{:else}<X size={13} />{/if}
				</span>
				{LABEL[capability]()}
				{#if problem}
					<span class="why">{sentence(problem)}</span>
					{#if action}
						<Button variant="outlined" size="sm" onclick={action.run}>{action.label}</Button>
					{/if}
				{/if}
			</li>
		{/each}
	</ul>
	{#if status.workflow_refused}
		{@const byApp = status.workflow_refused.by === "app"}
		<div class="gh-refused">
			<span>
				{m.crew_workspace_integrations_github_workflow_refused({ repo: status.workflow_refused.repo ?? "" })}
			</span>
			<Button
				variant="outlined"
				size="sm"
				onclick={byApp ? serverSettings : () => void githubCrew.startLogin(hostKey, true)}
			>
				{byApp
					? m.crew_workspace_integrations_github_fix_create_app()
					: m.crew_workspace_integrations_github_fix_workflows()}
			</Button>
		</div>
	{/if}
	{#if Object.keys(reasons).length}
		<div class="gh-again">
			<Button variant="ghost" size="sm" onclick={() => void githubCrew.loadServer(hostKey)}>
				{m.crew_accounts_check_again()}
			</Button>
		</div>
	{/if}
{/if}

<style>
	.gh-can {
		list-style: none;
		margin: 0;
		padding: 0 14px 6px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.gh-can li {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		padding: 3px 0;
	}
	.mark {
		display: flex;
		/* On the middle of the label's capitals. */
		translate: 0 1px;
		color: var(--ca-semantic-success);
	}
	.off .mark {
		color: var(--ca-semantic-error, #ef4444);
	}
	.why {
		flex: 1;
		min-width: 12em;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.gh-refused {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 4px 14px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.gh-note {
		margin: 0;
		padding: 4px 14px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.gh-again {
		padding: 0 6px 6px;
	}
</style>
