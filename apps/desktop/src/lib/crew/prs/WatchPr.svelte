<script lang="ts">
	/**
	 * WatchPr — the switch on a finished task's review (#1247): while it is on, a failed check or a review comment on this
	 * pull request wakes the crewmate, until it is merged or closed. The switch shows what the server holds.
	 */
	import { Switch, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { prOfUrl, watchOf } from "./prs.ts";

	let { url, crewmate, hostKey }: { url: string; crewmate: Crewmate; hostKey: string } = $props();

	const pr = $derived(prOfUrl(url));
	const watching = $derived(!!pr && !!watchOf(crewmate.triggers, pr.repo, pr.number));
	/** What was asked for, until the server's list says it. */
	let asked = $state<boolean | null>(null);
	const on = $derived(asked ?? watching);
	let saving = $state(false);
	$effect(() => {
		if (asked === watching) asked = null;
	});

	async function set(enabled: boolean) {
		if (!pr) return;
		saving = true;
		asked = enabled;
		try {
			await hostCall("crewmate_pr_watch", {
				...(hostKey ? { host: hostKey } : {}),
				crewmate: crewmate.id,
				repo: pr.repo,
				number: pr.number,
				enabled,
			});
		} catch (e) {
			asked = null;
			toast.error(errText(e));
		} finally {
			saving = false;
		}
	}
</script>

{#if pr}
	<div class="watch">
		<Switch
			size="sm"
			aria-label={m.crew_prs_watch()}
			checked={on}
			disabled={saving}
			onchange={(v) => void set(v)}
		/>
		<div>
			<span>{m.crew_prs_watch()}</span>
			<span class="muted" role="status">
				{on ? m.crew_prs_watch_on({ name: crewmate.name }) : m.crew_prs_watch_off()}
			</span>
		</div>
	</div>
{/if}

<style>
	.watch {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 8px;
	}
	.watch div {
		display: flex;
		flex-direction: column;
	}
	.muted {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
</style>
