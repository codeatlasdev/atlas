<!-- What the crewmate may spend, what it used today, and "raise for today" while a daily limit is used up (#692). -->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import { amount, raiseForToday, usdEnginesText } from "#lib/crew/budget.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import WallLimit from "./WallLimit.svelte";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const b = $derived(crewmate.budget);
	let raising = $state(false);

	async function raise() {
		raising = true;
		try {
			await raiseForToday(crew.selected?.hostKey ?? "", crewmate.id);
		} catch (e) {
			toast.error(errText(e));
		} finally {
			raising = false;
		}
	}
</script>

{#if b}
	<section class="card rows">
		<div class="row">
			<div class="row-text">
				<span class="row-label">{m.crew_budget_row_title()}</span>
				{#if b.limits.tokens_per_day != null}
					<span class="row-hint" class:warn={b.over.includes("tokens_per_day")}>
						{m.crew_budget_row_tokens({
							used: amount("tokens_per_day", b.used.tokens),
							max: amount("tokens_per_day", b.limits.tokens_per_day + b.raised.tokens),
						})}
					</span>
				{/if}
				{#if b.limits.usd_per_day != null}
					<span class="row-hint" class:warn={b.over.includes("usd_per_day")}>
						{m.crew_budget_row_usd({
							used: amount("usd_per_day", b.used.usd),
							max: amount("usd_per_day", b.limits.usd_per_day + b.raised.usd),
						})}
					</span>
					{#if !b.usd_reported}
						<span class="row-hint warn">{m.crew_budget_usd_not_reported()}</span>
					{/if}
				{/if}
				{#if b.limits.tasks_per_day != null}
					<span class="row-hint" class:warn={b.over.includes("tasks_per_day")}>
						{m.crew_budget_row_tasks({
							used: amount("tasks_per_day", b.used.tasks),
							max: amount("tasks_per_day", b.limits.tasks_per_day + b.raised.tasks),
						})}
					</span>
				{/if}
				{#if b.limits.wall_minutes_per_task != null}
					<WallLimit
						hostKey={crew.selected?.hostKey ?? ""}
						crewmateId={crewmate.id}
						minutes={b.limits.wall_minutes_per_task}
					/>
				{/if}
				{#if b.limits.usd_per_day != null}
					<span class="row-hint">{usdEnginesText()}</span>
				{/if}
				{#if b.over.length}
					<span class="row-hint warn">{m.crew_budget_row_over()}</span>
				{/if}
			</div>
			{#if b.over.length}
				<Button variant="outlined" size="sm" disabled={raising} onclick={() => void raise()}>
					{m.crew_budget_card_raise()}
				</Button>
			{/if}
		</div>
	</section>
{/if}
