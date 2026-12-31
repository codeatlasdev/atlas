<!--
  Who works on this server now: the crewmate, the task in its own words, the project and for how long. The tasks are
  read from this server by its key (a crewmate id is only unique per server). While it does not answer, what was last
  read stays, without a running time.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { useNow, clock } from "#lib/clock.svelte.ts";
	import { fmtElapsed, splitReadOnly, splitUi } from "#lib/crew/chat/taskView.ts";
	import FaceMark from "#lib/crew/FaceMark.svelte";
	import { parseTasks } from "#lib/crew/wire.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { hostCall } from "#lib/host.ts";
	import { plainText } from "#lib/plainText.ts";
	import { projectOfMate } from "#lib/place/origins.svelte.ts";
	import { crew, type Crewmate, type CrewmateTask } from "#lib/stores/crew.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, mates, online }: { hostKey: string; mates: Crewmate[]; online: boolean } = $props();

	useNow(30_000);
	const working = $derived(mates.filter((c) => c.state === "working"));
	/** The running task of each crewmate that was read, by its task id. */
	let tasks = $state<Record<string, CrewmateTask>>({});
	const wanted = $derived(working.map((c) => `${c.id}\n${c.running_task?.id ?? ""}`).join("\t"));
	$effect(() => {
		if (!online || !wanted) return;
		for (const [id, task] of wanted.split("\t").map((w) => w.split("\n")))
			if (task && !untrack(() => tasks[task])) void read(id, task);
	});

	async function read(id: string, taskId: string) {
		try {
			const r = await hostCall<{ tasks: CrewmateTask[] }>("crewmate_tasks", { host: hostKey, id, limit: 5 });
			const found = parseTasks(r.tasks ?? []).find((t) => t.id === taskId);
			if (found) tasks[taskId] = found;
		} catch {
			// The row keeps saying that it works; the chat says what went wrong.
		}
	}

	/** Until the task is read, the crewmate's name: the title of the list already says that it works. */
	function words(task: CrewmateTask | undefined, name: string): string {
		if (!task) return name;
		return plainText(splitUi(splitReadOnly(splitUi(task.prompt).prompt).prompt).prompt).split("\n")[0];
	}
</script>

<Group title={online ? m.place_working_title() : m.crew_server_page_home_working_last()}>
	{#each working as c (c.id)}
		{@const task = tasks[c.running_task?.id ?? ""]}
		<button class="work" onclick={() => void crewNav.openChat(hostKey, c.id, c.running_task?.id)}>
			<FaceMark seed={c.id} look={c.look} state="working" size={28} />
			<span class="what">{words(task, c.name)}</span>
			<span class="who">{[task && c.name, projectOfMate(hostKey, c.id)].filter(Boolean).join(" · ")}</span>
			<span class="age">
				{online && task
					? m.crew_server_page_home_for({
							time: fmtElapsed(Math.max(0, clock.now - (task.started_at ?? task.ts))),
						})
					: ""}
			</span>
		</button>
	{:else}
		<p class="none">{m.crew_server_page_home_nobody_working()}</p>
	{/each}
</Group>

<style>
	.work {
		display: grid;
		grid-template-columns: 32px minmax(0, 1fr) auto;
		column-gap: 12px;
		align-items: center;
		width: 100%;
		padding: 10px 16px;
		border: 0;
		background: none;
		color: inherit;
		font: inherit;
		text-align: left;
	}
	.work:hover {
		background: var(--ca-vibrancy-fill);
	}
	.work:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: -2px;
	}
	.work > :global(:first-child) {
		grid-row: span 2;
		justify-self: center;
	}
	.what,
	.who {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.what {
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.who {
		grid-column: 2;
		grid-row: 2;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.age {
		grid-column: 3;
		grid-row: 1 / span 2;
		font-size: 12px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
	}
	.none {
		margin: 0;
		padding: 13px 16px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
</style>
