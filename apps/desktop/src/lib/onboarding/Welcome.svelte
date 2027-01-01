<!--
	The way in: a picture on one side, one question at a time on the other. Find the projects, pick who to work with, and
	the next screen is the message box. The first run has it over the whole window; a window with no project, in its pane.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Checkbox, Spinner, toast } from "@codeatlasdev/ui";
	import { ArrowRight, Check, Copy, FolderOpen, Search } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { ago } from "#lib/components/sidebar/discovery.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { errText } from "#lib/api.ts";
	import { docsPage } from "#lib/crew/onboarding/docsLinks.ts";
	import { tilde } from "#lib/format.ts";
	import { formatNumber } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { engines, loadEngines } from "#lib/projectChat/chats.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { discovery } from "#lib/stores/discovery.svelte.ts";
	import { ACTIONS, choiceMeta, testId } from "./flow.ts";
	import { welcome as w } from "./firstRunState.svelte.ts";

	let { onfinish, onskip }: { onfinish: () => void; onskip?: () => void } = $props();

	// Asked while the person picks projects, so the last step is there when they reach it.
	let looking = $state(true);
	async function look(again = false) {
		looking = true;
		await loadEngines(again);
		looking = false;
	}
	onMount(() => void look());

	const SHOWN = 6;
	const listed = $derived(engines.list.filter((e) => e.state !== "missing"));
	const missing = $derived(engines.list.filter((e) => e.state === "missing"));
	/** The person's own choice before any, then one that answers now. */
	const chosen = $derived(
		listed.find((e) => e.id === picked) ??
			listed.find((e) => e.id === agents.defaultAgent && e.state !== "signed_out") ??
			listed.find((e) => e.state === "ready") ??
			listed[0],
	);
	let picked = $state<string>();

	async function begin() {
		if (chosen && chosen.id !== agents.defaultAgent)
			await agents.setDefault(chosen.id).catch((e) => toast.error(errText(e)));
		onfinish();
	}
	$effect(() => {
		w.begin = begin;
		return () => (w.begin = undefined);
	});

	async function copy(id: string) {
		await navigator.clipboard.writeText(builtinAgent(id)?.install ?? "");
		toast.success(m.onboarding_agent_copied());
	}
</script>

<div class="welcome" data-ground data-testid={testId(w.phase)} data-phase={w.phase}>
	<div class="picture" aria-hidden="true"></div>
	<main>
		{#key w.phase}
			<section aria-live="polite">
				{#if w.phase === "welcome"}
					<h1>{m.onboarding_welcome_title()}</h1>
					<p>{m.onboarding_welcome_body()}</p>
					<div class="actions">
						<Button size="lg" data-testid={ACTIONS.scan} onclick={() => void w.scan()}>
							{#snippet leading()}<Search size={16} />{/snippet}
							{m.onboarding_phases_find_my_projects()}
						</Button>
						{@render folder(ACTIONS.addFolder)}
					</div>
				{:else if w.phase === "scanning"}
					<h1>{m.onboarding_scan_title()}</h1>
					<p class="count">
						<Spinner size={13} />
						{m.onboarding_phases_projects_found()}: {formatNumber(w.choices.length)}
					</p>
					<ul aria-label={m.onboarding_phases_projects_found()}>
						{#each w.choices.slice(0, SHOWN) as f (f.path)}
							<li><span class="name"><b>{f.name}</b><small>{choiceMeta(f)}</small></span></li>
						{/each}
					</ul>
					<div class="actions">
						<Button variant="ghost" tone="neutral" onclick={() => void w.cancelScan()}>
							{m.onboarding_phases_stop()}
						</Button>
					</div>
				{:else if w.phase === "empty"}
					<h1>{m.onboarding_phases_no_projects_found_yet()}</h1>
					<p>{m.onboarding_phases_point_at_folder()}</p>
					<div class="actions">
						<Button size="lg" data-testid={ACTIONS.init} onclick={() => void w.addFolder()}>
							{#snippet leading()}<FolderOpen size={16} />{/snippet}
							{m.onboarding_phases_choose_a_project_folder()}
						</Button>
						<Button size="lg" variant="ghost" tone="neutral" onclick={() => void w.scan()}>
							{m.onboarding_phases_scan_again()}
						</Button>
					</div>
				{:else if w.phase === "results"}
					<h1>{m.onboarding_results_title()}</h1>
					<p>{m.onboarding_results_body()}</p>
					<ul class="long" aria-label={m.onboarding_phases_projects_to_add()}>
						{#each w.choices as f (f.path)}
							<li>
								<Checkbox
									checked={w.picked[f.path] ?? true}
									onchange={() => w.toggle(f.path)}
									aria-label={m.onboarding_phases_add_name({ name: f.name })}
								/>
								<span class="name"><b>{f.name}</b><small title={f.path}>{tilde(f.path)}</small></span>
								<small>{ago(f.modified)}</small>
							</li>
						{/each}
					</ul>
					<div class="actions">
						<Button
							size="lg"
							data-testid={ACTIONS.add}
							disabled={!w.chosen.length}
							loading={w.adding}
							onclick={() => void w.addChosen()}
						>
							{m.onboarding_results_add({ count: w.chosen.length })}
							{#snippet trailing()}<ArrowRight size={16} />{/snippet}
						</Button>
						{@render folder(undefined)}
					</div>
				{:else if w.phase === "agent"}
					<h1>{m.onboarding_agent_title()}</h1>
					<p>
						{listed.length || looking ? m.onboarding_agent_body() : m.onboarding_agent_none()}
					</p>
					{#if looking && !listed.length}
						<p class="count"><Spinner size={13} /> {m.onboarding_agent_looking()}</p>
					{/if}
					<div class="engines" role="radiogroup" aria-label={m.onboarding_agent_title()}>
						{#each listed as e (e.id)}
							<button
								type="button"
								role="radio"
								aria-checked={e === chosen}
								class:on={e === chosen}
								onclick={() => (picked = e.id)}
							>
								<AgentLogo agent={e.id} size={22} />
								<span class="name">
									<b>{e.name}</b>
									{#if e.state === "signed_out"}<small>{m.onboarding_agent_signed_out()}</small>{/if}
								</span>
								{#if e === chosen}<Check size={16} />{/if}
							</button>
						{/each}
						{#if !listed.length}
							{#each missing as e (e.id)}
								<button type="button" onclick={() => void copy(e.id)}>
									<AgentLogo agent={e.id} size={22} />
									<span class="name"><b>{e.name}</b><small>{builtinAgent(e.id)?.install}</small></span>
									<Copy size={14} />
								</button>
							{/each}
						{/if}
					</div>
					<div class="actions">
						{#if listed.length}
							<Button size="lg" data-testid={ACTIONS.finish} onclick={() => void begin()}>
								{m.onboarding_agent_begin()}
								{#snippet trailing()}<ArrowRight size={16} />{/snippet}
							</Button>
						{:else if !looking}
							<Button size="lg" onclick={() => void look(true)}>{m.onboarding_agent_check()}</Button>
						{/if}
					</div>
				{/if}
			</section>
		{/key}
		<footer>
			<a href={docsPage("getting-started")} target="_blank" rel="noreferrer">{m.crew_onboarding_docs()}</a>
			{#if onskip}
				<button type="button" data-testid={ACTIONS.skip} onclick={onskip}
					>{m.onboarding_hero_skip_for_now()}</button
				>
			{/if}
		</footer>
	</main>
</div>

{#snippet folder(id: string | undefined)}
	<Button size="lg" variant="ghost" tone="neutral" data-testid={id} onclick={() => void w.addFolder()}>
		{#snippet leading()}<FolderOpen size={16} />{/snippet}
		{m.onboarding_phases_add_a_folder()}
	</Button>
{/snippet}

<style>
	.welcome {
		position: absolute;
		inset: 0;
		display: flex;
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
	}
	.picture {
		flex: 0 0 44%;
		min-width: 0;
		background: url("./art/day.webp") center / cover;
	}
	:global(.dark) .picture {
		background-image: url("./art/night.webp");
	}
	main {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		padding: 48px 40px 24px;
	}
	section {
		display: flex;
		flex: 1;
		flex-direction: column;
		box-sizing: border-box;
		/* Every step begins at one height: an answer that arrives moves nothing, nor does the next question. */
		padding-top: clamp(0px, 24vh - 48px, 240px);
		gap: 12px;
		width: 100%;
		max-width: 440px;
		min-height: 0;
		margin: 0 auto;
		animation: in 260ms var(--ease) backwards;
	}
	@keyframes in {
		from {
			opacity: 0;
			transform: translateY(8px);
		}
	}
	h1 {
		margin: 0;
		font-size: 32px;
		font-weight: 650;
		line-height: 1.15;
		letter-spacing: -0.025em;
		text-wrap: balance;
	}
	p {
		margin: 0;
		font-size: 15px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		text-wrap: pretty;
	}
	/* This drawing sits high in its box (app.css has the others). */
	.actions :global(.lucide-folder-open) {
		translate: 0 0.75px;
	}
	.count {
		display: flex;
		align-items: center;
		gap: 8px;
		font-variant-numeric: tabular-nums;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		padding-top: 16px;
	}
	ul {
		display: flex;
		flex-direction: column;
		margin: 8px -12px 0;
		padding: 0;
		list-style: none;
	}
	.long {
		min-height: 120px;
		overflow-y: auto;
	}
	li,
	.engines button {
		display: flex;
		flex: none;
		align-items: center;
		gap: 12px;
		min-height: 44px;
		padding: 4px 12px;
		box-sizing: border-box;
	}
	.name {
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		text-align: start;
	}
	b {
		font-size: 14px;
		font-weight: 550;
	}
	small {
		overflow: hidden;
		font-size: 12px;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--ca-text-secondary);
	}
	.engines {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin-top: 8px;
		overflow-y: auto;
	}
	.engines button {
		min-height: 52px;
		border: 1px solid transparent;
		border-radius: 14px;
		background: none;
		font: inherit;
		color: inherit;
	}
	.engines button:hover {
		background: var(--ca-vibrancy-fill);
	}
	.engines button.on {
		border-color: var(--atlas-hairline);
		background: var(--atlas-glass);
		box-shadow: inset 0 1px 0 var(--atlas-light);
	}
	footer {
		display: flex;
		justify-content: space-between;
		width: 100%;
		max-width: 440px;
		margin: 0 auto;
	}
	footer :is(a, button) {
		margin: 0 -8px;
		padding: 4px 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		font-size: 13px;
		text-decoration: none;
		color: var(--ca-text-secondary);
	}
	footer :is(a, button):hover {
		color: var(--ca-text-primary);
	}
	@media (max-width: 860px) {
		.picture {
			display: none;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		section {
			animation: none;
		}
	}
</style>
