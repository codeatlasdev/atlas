<!-- Preview a change: try a policy change on a recording of a task that already happened. Nothing runs, nothing is
     spent and nothing is applied: hostd plays the recording in a scratch copy of the crew and says which decisions the
     change would move (R11, #708). -->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import {
		type DryReport,
		type Replay,
		lines,
		listReplays,
		parsePolicyText,
		preview,
	} from "#lib/crew/dryRun.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	let replays = $state<Replay[]>([]);
	let loaded = $state(false);
	let picked = $state("");
	let text = $state("");
	let invalid = $state(false);
	let running = $state(false);
	let report = $state<DryReport | null>(null);

	$effect(() => {
		const key = hostKey;
		const id = crewmate.id;
		loaded = false;
		report = null;
		listReplays(key, id)
			.then((r) => {
				replays = r.replays;
				picked = r.replays[0]?.ref ?? "";
			})
			.catch((e) => toast.error(errText(e)))
			.finally(() => (loaded = true));
	});

	async function run() {
		const policy = parsePolicyText(text);
		invalid = policy === null;
		if (policy === null || !picked) return;
		running = true;
		try {
			report = await preview(hostKey, crewmate.id, picked, policy);
		} catch (e) {
			toast.error(errText(e));
		} finally {
			running = false;
		}
	}

	const shown = $derived(report ? lines(report) : []);
</script>

<section class="card">
	<p class="row-hint">{m.crew_dry_run_intro()}</p>
	{#if loaded && replays.length === 0}
		<p class="row-hint">{m.crew_dry_run_no_recordings({ command: `atlas crew record ${crewmate.id} on` })}</p>
	{:else}
		<label class="field">
			<span class="row-label">{m.crew_dry_run_recording()}</span>
			<select class="field-select" bind:value={picked}>
				{#each replays as r (r.ref)}
					<option value={r.ref}>{r.ref}</option>
				{/each}
			</select>
		</label>
		<label class="field">
			<span class="row-label">{m.crew_dry_run_policy()}</span>
			<textarea
				class="field-input mono"
				rows="7"
				spellcheck="false"
				bind:value={text}
				aria-invalid={invalid}
				placeholder={'{"scope": "crew", "rules": [ … ]}'}
			></textarea>
			<span class="row-hint" class:warn={invalid}>
				{invalid ? m.crew_dry_run_policy_invalid() : m.crew_dry_run_policy_hint()}
			</span>
		</label>
		<div>
			<Button size="sm" disabled={running || !picked} onclick={() => void run()}>
				{running ? m.crew_dry_run_running() : m.crew_dry_run_preview()}
			</Button>
		</div>
	{/if}
</section>

{#if report}
	<section class="card">
		<span class="row-label">
			{report.summary.changed === 0
				? m.crew_dry_run_none_changed()
				: m.crew_dry_run_changed({ count: report.summary.changed })}
		</span>
		<ul class="steps">
			{#each shown as l (l.n)}
				<li class:changed={l.changed}>
					{l.text}{#if l.afterStop}<span class="after"> · {m.crew_dry_run_after_stop()}</span>{/if}
				</li>
			{/each}
		</ul>
		<span class="row-hint">{m.crew_dry_run_spent()}</span>
	</section>
{/if}

<style>
	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.mono {
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
	}
	.steps {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
	}
	.steps li.changed {
		font-weight: 600;
	}
	.after {
		color: var(--ca-text-secondary);
	}
</style>
