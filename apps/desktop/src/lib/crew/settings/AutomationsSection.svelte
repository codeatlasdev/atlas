<!-- Automations: the crewmate's triggers (toggle / edit from the list) and the add / edit dialog. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { clock } from "#lib/clock.svelte.ts";
	import { Button, toast } from "@codeatlasdev/ui";
	import type { Crewmate, Trigger, TriggerKind } from "#lib/crew.ts";
	import { describeNext, describeTrigger, isEditableTrigger } from "#lib/crew/automations.ts";
	import { optionIn } from "#lib/crew/motion.ts";
	import { m } from "#lib/i18n/m.ts";
	import { hostCall } from "#lib/host.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import { triggerIcon } from "#lib/crew/settings/triggerIcons.ts";
	import { continues } from "#lib/crew/profile/engine.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { crewmate, settings }: { crewmate: Crewmate; settings: CrewmateSettings } = $props();

	const triggers = $derived(crewmate.triggers ?? []);
	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const server = $derived(crew.servers.find((h) => h.key === hostKey));
	/** The crew server has the limits of an automation (`start_gate`, #690). */
	const limits = $derived(server?.startGateCap === true);
	/** The crew server can start an automation by hand (`crew_trigger_run`). */
	const canRun = $derived(server?.triggerRunCap === true);
	/** The server has `session` on an automation (`crew_session`, #1063) and the crewmate's engine keeps a conversation. */
	const session = $derived(server?.sessionCap === true && continues(crewmate));
	/** The server also has `session: per_subject` (`crew_session_subject`, #1323). */
	const sessionSubject = $derived(server?.sessionSubjectCap === true);
	/** The other crewmates of the server: an after-crewmate automation follows one of them, by id. */
	const others = $derived(
		(server?.crewmates ?? []).filter((c) => c.id !== crewmate.id).map((c) => ({ id: c.id, name: c.name })),
	);
	const nameOf = (id: string) => server?.crewmates.find((c) => c.id === id)?.name;

	// The server's public address, for the URL a webhook automation gives the sender.
	let publicUrl = $state<string | undefined>();
	onMount(() => {
		void hostCall<{ public_url?: string | null }>("crew_settings_get", hostKey ? { host: hostKey } : {})
			.then((r) => (publicUrl = r.public_url || undefined))
			.catch(() => {});
	});

	let dialogOpen = $state(false);
	let editing = $state<Trigger | null>(null);

	// "Next: in 5 min" ticks.
	let now = $state(Date.now());
	onMount(() => clock.every(1000, () => (now = Date.now())));

	function openDialog(t: Trigger | null) {
		// A kind this build does not know has no form: it stays as saved and goes back unchanged with the list.
		if (t && !isEditableTrigger(t.kind)) return;
		editing = t;
		dialogOpen = true;
	}

	/** True when saved: the dialog closes; a refusal is toasted by `settings` and leaves the dialog open. */
	const save = (trig: Trigger) => settings.saveTrigger(triggers, trig);

	/** Deleted at once, with an Undo that puts it back (as Gmail and Linear do), not a question. */
	async function remove(trig: Trigger): Promise<boolean> {
		if (!(await settings.deleteTrigger(triggers, trig.id))) return false;
		const owner = { hostKey, id: crewmate.id };
		toast.info(m.crew_settings_automations_section_deleted(), {
			action: {
				label: m.common_action_undo(),
				onClick: () => {
					// Saving writes to the crewmate that is open: only put it back there.
					if (crew.selected?.hostKey !== owner.hostKey || crew.selected.crewmateId !== owner.id) {
						toast.error(m.crew_settings_automations_section_undo_elsewhere({ name: crewmate.name }));
						return;
					}
					void settings.saveTrigger(crewmate.triggers ?? [], trig);
				},
			},
		});
		return true;
	}

	/** The automations being started by hand: one press, one task, until the server answers. */
	let running = $state<string[]>([]);
	async function runNow(trig: Trigger) {
		running = [...running, trig.id];
		try {
			await settings.runTrigger(trig.id, crewmate.name);
		} finally {
			running = running.filter((id) => id !== trig.id);
		}
	}

	/** The switches being saved: a switch waits for the server's answer and shows what it says. */
	let toggling = $state<string[]>([]);
	async function toggle(trig: Trigger, el: HTMLInputElement) {
		const on = el.checked;
		toggling = [...toggling, trig.id];
		try {
			// A refused save toasts; the row still holds the old value, so the switch goes back to it.
			if (!(await settings.toggleTrigger(triggers, trig.id, on))) el.checked = !on;
		} finally {
			toggling = toggling.filter((id) => id !== trig.id);
		}
	}
</script>

{#if triggers.length > 0}
	<section class="card rows">
		{#each triggers as trig, i (trig.id)}
			{@const TrigIcon = triggerIcon(trig.kind.type as TriggerKind)}
			{@const editable = isEditableTrigger(trig.kind)}
			{@const label = describeTrigger(trig.kind, trig.tz, nameOf)}
			<!-- tabindex is set exactly when role="button" (an editable row); Svelte cannot see that coupling. -->
			<!-- svelte-ignore a11y_no_static_element_interactions, a11y_no_noninteractive_tabindex -->
			<div
				class="row automation-row"
				class:automation-row--fixed={!editable}
				role={editable ? "button" : undefined}
				tabindex={editable ? 0 : undefined}
				aria-label={editable
					? m.crew_settings_automations_section_edit_automation_named({ what: label })
					: undefined}
				onclick={() => openDialog(trig)}
				onkeydown={(e) => e.key === "Enter" && openDialog(trig)}
				in:optionIn={{ index: i }}
			>
				<span class="auto-icon" aria-hidden="true"><TrigIcon size={15} /></span>
				<div class="row-text auto-text">
					<span class="row-label">{label}</span>
					{#if trig.prompt}<span class="row-hint auto-prompt">{trig.prompt}</span>{/if}
					{#if !editable}
						<span class="row-hint">{m.crew_settings_automations_section_newer_atlas()}</span>
					{/if}
					{#if trig.invalid}
						<span class="row-hint auto-invalid">
							{m.settings_automation_invalid({ reason: trig.invalid })}
						</span>
					{:else if trig.next_fire && trig.enabled}
						<span class="row-hint">
							{m.crew_settings_automations_section_next({ when: describeNext(trig.next_fire, now) })}
						</span>
					{/if}
				</div>
				{#if canRun}
					<Button
						size="sm"
						variant="outlined"
						disabled={!trig.enabled || running.includes(trig.id)}
						aria-label={m.crew_settings_automations_section_run_now_named({ what: label })}
						onclick={(e: MouseEvent) => {
							e.stopPropagation();
							void runNow(trig);
						}}
					>
						{m.crew_settings_automations_section_run_now()}
					</Button>
				{/if}
				<!-- A switch, not a checkbox: on/off is the one thing to do from the row. -->
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				<input
					class="switch"
					type="checkbox"
					role="switch"
					checked={trig.enabled}
					disabled={!editable || toggling.includes(trig.id)}
					aria-label={m.crew_settings_automations_section_automation_on()}
					onclick={(e) => e.stopPropagation()}
					onchange={(e) => void toggle(trig, e.currentTarget as HTMLInputElement)}
				/>
			</div>
		{/each}
	</section>
{:else}
	<section class="card empty-card">
		<span class="row-label">{m.crew_settings_automations_section_no_automations_yet()}</span>
		<p class="row-hint">
			{m.crew_settings_automations_section_add_one_below_or_just({ name: crewmate.name })}
		</p>
	</section>
{/if}
<div class="pane-actions">
	<Button size="sm" variant="outlined" onclick={() => openDialog(null)}>
		{m.crew_settings_automations_section_add_automation()}
	</Button>
</div>

<!-- A chunk of its own: the dialog and its fields carry their messages, which must not grow the startup bundle. -->
{#await import("#lib/crew/automation/AutomationDialog.svelte") then { default: AutomationDialog }}
	<AutomationDialog
		bind:open={dialogOpen}
		trigger={editing}
		crewmateName={crewmate.name}
		crewmateId={crewmate.id}
		crewmates={others}
		{publicUrl}
		tz={Intl.DateTimeFormat().resolvedOptions().timeZone}
		{limits}
		{session}
		{sessionSubject}
		onsave={save}
		ondelete={remove}
	/>
{/await}

<style>
	.automation-row {
		justify-content: flex-start;
		gap: 12px;
		margin: 0 -16px;
		padding: 14px 16px;
		cursor: default;
		transition: background 80ms;
	}
	.automation-row:hover {
		background: var(--ca-vibrancy-fill);
	}
	/* A trigger this build cannot edit: nothing to click. */
	.automation-row--fixed,
	.automation-row--fixed:hover {
		background: none;
	}
	.automation-row:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: -2px;
	}
	.card.rows .automation-row:first-child {
		border-top-left-radius: 12px;
		border-top-right-radius: 12px;
	}
	.card.rows .automation-row:last-child {
		border-bottom-left-radius: 12px;
		border-bottom-right-radius: 12px;
	}
	.auto-invalid {
		color: var(--ca-semantic-error);
	}
	.empty-card {
		align-items: flex-start;
	}

	/* iOS-style switch on a native checkbox (keeps keyboard and screen-reader behaviour). */
	.switch {
		appearance: none;
		flex: none;
		position: relative;
		width: 34px;
		height: 20px;
		margin: 0;
		border-radius: 999px;
		background: color-mix(in oklab, var(--ca-text-primary) 18%, transparent);
		cursor: default;
		transition: background 140ms;
	}
	.switch::after {
		content: "";
		position: absolute;
		top: 2px;
		left: 2px;
		width: 16px;
		height: 16px;
		border-radius: 50%;
		background: #fff;
		box-shadow: 0 1px 2px rgb(0 0 0 / 0.3);
		transition: transform 140ms;
	}
	.switch:checked {
		background: var(--ca-semantic-success);
	}
	.switch:checked::after {
		transform: translateX(14px);
	}
	.switch:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: 2px;
	}
</style>
