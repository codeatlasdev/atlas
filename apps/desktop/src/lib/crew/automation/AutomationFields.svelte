<!--
  The fields of the chosen trigger kind in the add / edit automation dialog (schedule builder or cron, interval,
  GitHub, file, after-crewmate, service, webhook). State is the AutomationForm the dialog owns.
-->
<script lang="ts">
	import { Button, Checkbox, NumberField, Select, TextField, Time, TimeField, toast } from "@codeatlasdev/ui";
	import { Check, Copy } from "@lucide/svelte";
	import type { Trigger } from "#lib/crew.ts";
	import { webhookUrl } from "#lib/crew/automations.ts";
	import { sessionOptions } from "#lib/crew/profile/sessionOptions.ts";
	import { FILTER_FIELDS, type AutomationForm } from "#lib/crew/automation/automationForm.svelte.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { appLocale } from "#lib/i18n/locale.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import Rich from "#lib/i18n/Rich.svelte";
	import type { Snippet } from "svelte";

	let {
		form,
		trigger,
		tz,
		limits = false,
		session = false,
		sessionSubject = false,
		crewmates = [],
		crewmateId = "",
		publicUrl,
	}: {
		form: AutomationForm;
		trigger: Trigger | null;
		tz?: string;
		limits?: boolean;
		/** The server and the crewmate's engine can carry a conversation on (`crew_session`): the select shows. */
		session?: boolean;
		/** The server also has `session: per_subject` (`crew_session_subject`): a GitHub automation can offer it. */
		sessionSubject?: boolean;
		/** The other crewmates of the server: what an after-crewmate automation can follow. */
		crewmates?: Array<{ id: string; name: string }>;
		/** This crewmate's id and its server's public address: the webhook URL is built from them. */
		crewmateId?: string;
		publicUrl?: string;
	} = $props();

	// The token shows before Save, as the webhook settings of GitHub and Zapier do: it is made when the kind is chosen.
	$effect(() => {
		if (form.kind === "webhook") form.ensureWebhookToken();
	});
	const hookUrl = $derived(form.webhookToken ? webhookUrl(publicUrl, crewmateId, form.webhookToken) : "");
	let copied = $state(false);
	async function copyUrl() {
		try {
			await navigator.clipboard.writeText(hookUrl);
			copied = true;
			setTimeout(() => (copied = false), 1500);
		} catch {
			toast.error(m.crew_automation_fields_copy_failed());
		}
	}

	const sentence = $derived(form.liveSentence(tz));

	const FILTER_LABELS = $derived<Record<string, string>>({
		labels: m.crew_automation_filters_field_labels(),
		author: m.crew_automation_filters_field_author(),
		title: m.crew_automation_filters_field_title(),
		draft: m.crew_automation_filters_field_draft(),
		head_branch: m.crew_automation_filters_field_head_branch(),
		base_branch: m.crew_automation_filters_field_base_branch(),
		workflow: m.crew_automation_deploy_field_workflow(),
		conclusion: m.crew_automation_deploy_field_conclusion(),
		environment: m.crew_automation_deploy_field_environment(),
		state: m.crew_automation_deploy_field_state(),
	});
	/**
	 * GitHub's own words, the values a person types into a rule. They reach the messages as arguments, so a translator
	 * never sees them as prose, and they are drawn as code wherever a sentence names them.
	 */
	const GITHUB = {
		success: "success",
		failure: "failure",
		cancelled: "cancelled",
		error: "error",
		production: "production",
		file: "deploy.yml",
	};
	/** What a rule's value looks like, for the fields that have an example; the others say the generic one. */
	const VALUE_PLACEHOLDERS = $derived<Record<string, string>>({
		draft: "false",
		workflow: m.crew_automation_deploy_placeholder_workflow(GITHUB),
		conclusion: m.crew_automation_deploy_placeholder_conclusion(GITHUB),
		environment: m.crew_automation_deploy_placeholder_environment(GITHUB),
		state: m.crew_automation_deploy_placeholder_state(GITHUB),
	});
	/** The placeholders that are only GitHub's values: the field draws them in the mono face the value is typed in. */
	const LITERAL_PLACEHOLDER = new Set(["conclusion", "environment", "state"]);
	const OP_LABELS = $derived<Record<string, string>>({
		any_of: m.crew_automation_filters_op_any_of(),
		none_of: m.crew_automation_filters_op_none_of(),
		is_one_of: m.crew_automation_filters_op_is_one_of(),
		contains: m.crew_automation_filters_op_contains(),
		starts_with: m.crew_automation_filters_op_starts_with(),
		is: m.crew_automation_filters_op_is(),
	});

	const UNITS = $derived([
		{ value: "minutes", label: m.crew_automation_fields_unit_minutes() },
		{ value: "hours", label: m.crew_automation_fields_unit_hours() },
		{ value: "days", label: m.crew_automation_fields_unit_days() },
	]);

	const GITHUB_EVENTS = $derived([
		{ ev: "pr_opened", label: m.crew_automation_fields_github_pr_opened() },
		{ ev: "pr_review_requested", label: m.crew_automation_fields_github_review_requested() },
		{ ev: "issue_opened", label: m.crew_automation_fields_github_issue_opened() },
		{ ev: "ci_failed", label: m.crew_automation_fields_github_ci_failed() },
		{ ev: "ci_passed", label: m.crew_automation_fields_github_ci_passed() },
		{ ev: "pr_synchronize", label: m.crew_automation_fields_github_pr_synchronize() },
		{ ev: "release", label: m.crew_automation_fields_github_release() },
		{ ev: "mention", label: m.crew_automation_fields_github_mention() },
		{ ev: "issue_assigned", label: m.crew_automation_fields_github_issue_assigned() },
		{ ev: "pr_review_comment", label: m.crew_automation_fields_github_review_comment() },
		{ ev: "issue_comment", label: m.crew_automation_fields_github_issue_comment() },
		{ ev: "workflow_run", label: m.crew_automation_deploy_event_workflow_run() },
		{ ev: "deployment_status", label: m.crew_automation_deploy_event_deployment_status() },
	]);

	// Sunday-first, like `scheduleDays`; 2024-01-07 is a Sunday. Weekday names come from Intl, never typed.
	const dayLabels = $derived(
		Array.from({ length: 7 }, (_, d) => ({
			short: dateTime(new Date(2024, 0, 7 + d), { weekday: "narrow" }),
			full: dateTime(new Date(2024, 0, 7 + d), { weekday: "short" }),
		})),
	);
</script>

<div class="fields">
	{#if form.kind === "schedule"}
		{#if !form.customCronMode}
			<!-- Day chips -->
			<div class="field-row">
				<span class="field-label">{m.crew_automation_fields_days()}</span>
				<div class="day-chips" role="group" aria-label={m.crew_automation_fields_days_of_week()}>
					{#each dayLabels as day, d}
						<button
							class="day-chip"
							class:on={form.scheduleDays.includes(d)}
							aria-pressed={form.scheduleDays.includes(d)}
							aria-label={day.full}
							onclick={() => form.toggleDay(d)}
						>
							{day.short}
						</button>
					{/each}
				</div>
			</div>

			<!-- Presets -->
			<div class="field-row">
				<span class="field-label"></span>
				<div class="presets">
					<button
						class="preset-btn"
						class:active={form.scheduleDays.length === 7}
						onclick={() => (form.scheduleDays = [0, 1, 2, 3, 4, 5, 6])}
					>
						{m.crew_automation_fields_every_day()}
					</button>
					<button
						class="preset-btn"
						class:active={[...form.scheduleDays].sort().join() === "1,2,3,4,5"}
						onclick={() => (form.scheduleDays = [1, 2, 3, 4, 5])}
					>
						{m.crew_automation_fields_weekdays()}
					</button>
				</div>
			</div>

			<!-- Time -->
			<div class="field-row">
				<span class="field-label" aria-hidden="true">{m.crew_automation_fields_time()}</span>
				<TimeField
					size="sm"
					width="240px"
					hideLabel
					label={m.crew_automation_fields_time()}
					locale={appLocale()}
					value={new Time(form.scheduleHour, form.scheduleMinute)}
					onchange={(t) => {
						if (!t) return;
						form.scheduleHour = t.hour;
						form.scheduleMinute = t.minute;
					}}
				/>
			</div>

			<!-- Live sentence -->
			{#if sentence}
				<p class="live-sentence">{sentence}</p>
			{/if}
		{:else}
			<!-- Custom cron input -->
			<div class="field-row">
				<label class="field-label" for="custom-cron">{m.crew_automation_fields_cron()}</label>
				<input
					id="custom-cron"
					class="cron-input"
					bind:value={form.customCron}
					placeholder="0 9 * * 1-5"
					aria-label={m.crew_automation_fields_cron_expression()}
				/>
			</div>
			{#if sentence}
				<p class="live-sentence">{sentence}</p>
			{/if}
		{/if}

		<button class="toggle-cron" onclick={() => (form.customCronMode = !form.customCronMode)}>
			{#if form.customCronMode}← {m.crew_automation_fields_use_builder()}{:else}{m.crew_automation_fields_custom_cron()}
				→{/if}
		</button>
	{:else if form.kind === "interval"}
		<div class="field-row">
			<span class="field-label" aria-hidden="true">{m.crew_automation_fields_every()}</span>
			<NumberField
				size="sm"
				width="240px"
				hideLabel
				label={m.crew_automation_fields_interval_amount()}
				min={1}
				bind:value={form.intervalValue}
			>
				{#snippet suffix()}
					<Select
						size="sm"
						width="110px"
						hideLabel
						label={m.crew_automation_fields_interval_unit()}
						bind:value={form.intervalUnit}
						options={UNITS}
					/>
				{/snippet}
			</NumberField>
		</div>
	{:else if form.kind === "github"}
		<div class="field-row">
			<label class="field-label" for="gh-repo">{m.crew_automation_fields_repo()}</label>
			<!-- i18n-ignore: an example owner/repo name, not prose -->
			<input
				id="gh-repo"
				class="text-input"
				bind:value={form.githubRepo}
				placeholder="owner/repo"
				aria-label={m.crew_automation_fields_github_repo()}
				aria-invalid={form.problem === "repo"}
			/>
		</div>
		{#if form.problem === "repo"}<p class="problem" role="status">{m.crew_automation_problem_repo()}</p>{/if}
		<div class="field-row">
			<span class="field-label">{m.crew_automation_fields_events()}</span>
			<div class="check-list">
				{#each GITHUB_EVENTS as ev}
					<Checkbox
						label={ev.label}
						checked={form.githubEvents.has(ev.ev)}
						onchange={(on) => form.toggleGithubEvent(ev.ev, on)}
					/>
				{/each}
			</div>
		</div>
		{#if form.problem === "events"}<p class="problem" role="status">
				{m.crew_automation_problem_events()}
			</p>{/if}
		{#if form.githubEvents.has("ci_failed") || form.githubEvents.has("ci_passed")}
			<p class="hint">{m.crew_automation_fields_ci_poll_hint()}</p>
		{/if}
		{#if form.githubEvents.has("workflow_run")}
			<p class="hint">
				{m.crew_automation_deploy_workflow_hint()}
				{#if form.hasFilter("conclusion")}
					{m.crew_automation_deploy_workflow_replaced()}
				{:else}
					<Rich parts={m.crew_automation_deploy_workflow_default.parts(GITHUB)} tags={{ code }} />
				{/if}
			</p>
		{/if}
		{#if form.githubEvents.has("deployment_status")}
			<p class="hint">
				{m.crew_automation_deploy_deployment_hint()}
				{#if form.hasFilter("state")}
					{m.crew_automation_deploy_deployment_replaced()}
				{:else}
					<Rich parts={m.crew_automation_deploy_deployment_default.parts(GITHUB)} tags={{ code }} />
				{/if}
			</p>
		{/if}
		{#if form.githubEvents.has("issue_comment")}
			<div class="field-row">
				<span class="field-label wide" aria-hidden="true">{m.crew_automation_fields_follow_days()}</span>
				<NumberField
					bind:value={form.githubFollowDays}
					label={m.crew_automation_fields_follow_days()}
					hideLabel
					min={0}
					max={365}
					size="sm"
					width="auto"
					error={form.problem === "follow_days" ? m.crew_automation_problem_follow_days() : undefined}
				/>
			</div>
			<p class="hint">{m.crew_automation_fields_follow_days_hint()}</p>
		{/if}
		{#if form.githubEvents.has("issue_assigned")}
			<div class="field-row">
				<label class="field-label" for="gh-assignee">{m.crew_automation_fields_assignee()}</label>
				<!-- i18n-ignore: an example GitHub login, not prose -->
				<input
					id="gh-assignee"
					class="text-input"
					bind:value={form.githubAssignee}
					placeholder="octocat"
					autocomplete="off"
					aria-invalid={form.problem === "assignee"}
				/>
			</div>
			{#if form.problem === "assignee"}
				<p class="problem" role="status">{m.crew_automation_problem_assignee()}</p>
			{/if}
		{/if}
		<div class="field-row top">
			<span class="field-label">{m.crew_automation_fields_filters()}</span>
			<div class="filters">
				{#each form.githubFilters as row, i}
					<div class="filter-row">
						<Select
							size="sm"
							width="130px"
							hideLabel
							label={m.crew_automation_fields_filters()}
							value={row.field}
							options={form.filterFieldsFor(row.field).map((f) => ({ value: f, label: FILTER_LABELS[f] }))}
							onchange={(f) => form.setFilterField(i, f)}
						/>
						<Select
							size="sm"
							width="150px"
							hideLabel
							label={m.crew_automation_fields_filters()}
							bind:value={row.op}
							options={(FILTER_FIELDS[row.field] ?? [row.op]).map((op) => ({
								value: op,
								label: OP_LABELS[op] ?? op,
							}))}
						/>
						<div class="rule-value" class:literal={LITERAL_PLACEHOLDER.has(row.field)}>
							<TextField
								size="sm"
								width="100%"
								hideLabel
								bind:value={row.value}
								placeholder={VALUE_PLACEHOLDERS[row.field] ?? m.crew_automation_filters_value_placeholder()}
								autocomplete="off"
								label={m.crew_automation_fields_filters()}
								aria-invalid={form.problem === "filters" && !row.value.trim()}
							/>
						</div>
						<button
							class="preset-btn"
							aria-label={m.crew_automation_filters_remove()}
							onclick={() => form.removeFilter(i)}
						>
							×
						</button>
					</div>
				{/each}
				<button class="preset-btn add-filter" onclick={() => form.addFilter()}>
					{m.crew_automation_filters_add()}
				</button>
			</div>
		</div>
		{#if form.githubFilters.length}<p class="hint">{m.crew_automation_filters_hint()}</p>{/if}
		{#if form.problem === "filters"}<p class="problem" role="status">
				{m.crew_automation_problem_filters()}
			</p>{/if}
	{:else if form.kind === "file"}
		<div class="field-row">
			<label class="field-label" for="file-path">{m.crew_automation_fields_path()}</label>
			<!-- i18n-ignore: an example path, not prose -->
			<input
				id="file-path"
				class="text-input"
				bind:value={form.filePath}
				placeholder="/path/to/dir"
				aria-label={m.crew_automation_fields_watch_path()}
				aria-invalid={form.problem === "path"}
			/>
		</div>
		{#if form.problem === "path"}<p class="problem" role="status">{m.crew_automation_problem_path()}</p>{/if}
		<div class="field-row">
			<label class="field-label" for="file-glob">{m.crew_automation_fields_glob()}</label>
			<!-- i18n-ignore: an example glob pattern, not prose -->
			<input
				id="file-glob"
				class="text-input"
				bind:value={form.fileGlob}
				placeholder="**/*.ts"
				aria-label={m.crew_automation_fields_file_glob()}
			/>
		</div>
	{:else if form.kind === "crewmate"}
		<div class="field-row">
			<span class="field-label" aria-hidden="true">{m.crew_automation_fields_source_crewmate()}</span>
			<Select
				size="sm"
				width="240px"
				hideLabel
				label={m.crew_automation_fields_source_crewmate()}
				placeholder={m.crew_automation_fields_choose_crewmate()}
				bind:value={form.crewmateChainFrom}
				disabled={crewmates.length === 0}
				options={crewmates.map((c) => ({ value: c.id, label: c.name }))}
			/>
		</div>
		{#if crewmates.length === 0}
			<p class="problem" role="status">{m.crew_automation_problem_no_other_crewmate()}</p>
		{:else if form.problem === "crewmate"}
			<p class="problem" role="status">{m.crew_automation_problem_crewmate()}</p>
		{/if}
		<div class="field-row">
			<span class="field-label" aria-hidden="true">{m.crew_automation_fields_when()}</span>
			<Select
				size="sm"
				width="240px"
				hideLabel
				label={m.crew_automation_fields_when_to_trigger()}
				bind:value={form.crewmateChainOn}
				options={[
					{ value: "done", label: m.crew_automation_fields_finishes() },
					{ value: "failed", label: m.crew_automation_fields_fails() },
				]}
			/>
		</div>
	{:else if form.kind === "service"}
		<div class="field-row">
			<label class="field-label" for="svc-name">{m.crew_automation_fields_service()}</label>
			<input
				id="svc-name"
				class="text-input"
				bind:value={form.serviceName}
				placeholder={m.crew_automation_fields_service_name()}
				aria-label={m.crew_automation_fields_service_name()}
				aria-invalid={form.problem === "service"}
			/>
		</div>
		{#if form.problem === "service"}<p class="problem" role="status">
				{m.crew_automation_problem_service()}
			</p>{/if}
		<div class="field-row">
			<label class="field-label" for="svc-dir">{m.crew_automation_fields_project_dir()}</label>
			<!-- i18n-ignore: an example path, not prose -->
			<input
				id="svc-dir"
				class="text-input"
				bind:value={form.serviceProjectDir}
				placeholder="/path/to/project"
				aria-label={m.crew_automation_fields_project_directory()}
			/>
		</div>
		<div class="field-row">
			<span class="field-label" aria-hidden="true">{m.crew_automation_fields_when()}</span>
			<Select
				size="sm"
				width="240px"
				hideLabel
				label={m.crew_automation_fields_when_to_trigger()}
				bind:value={form.serviceOn}
				options={[
					{ value: "failed", label: m.crew_automation_fields_fails() },
					{ value: "recovered", label: m.crew_automation_fields_recovers() },
				]}
			/>
		</div>
	{:else if form.kind === "webhook"}
		<p class="hint">{m.crew_automation_fields_webhook_hint()}</p>
		<div class="field-row">
			<span class="field-label">{m.crew_automation_fields_webhook_url()}</span>
			<code class="token-display url">{hookUrl}</code>
			<Button size="sm" variant="ghost" onclick={() => void copyUrl()}>
				{#snippet leading()}{#if copied}<Check size={13} />{:else}<Copy size={13} />{/if}{/snippet}
				{copied ? m.crew_automation_fields_copied() : m.common_action_copy()}
			</Button>
		</div>
		{#if !publicUrl}<p class="hint">{m.crew_automation_fields_webhook_no_public()}</p>{/if}
	{/if}

	<!-- Limits (every kind), on a server that has them -->
	{#if session}
		<div class="field-row">
			<span class="field-label wide" id="automation-session-label">{m.crew_profile_session_label()}</span>
			<div class="session-select">
				<Select
					size="sm"
					aria-labelledby="automation-session-label"
					options={sessionOptions({
						inherit: true,
						// Only a GitHub event is about an issue or pull request: no other automation has a subject.
						subject: sessionSubject && (form.kind === "github" || form.session === "per_subject"),
					})}
					bind:value={form.session}
				/>
			</div>
		</div>
		<p class="hint">
			{form.session === "per_subject"
				? m.crew_profile_session_automation_subject_hint()
				: m.crew_profile_session_automation_hint()}
		</p>
	{/if}
	{#if limits}
		<div class="limits">
			<span class="limits-title">{m.crew_automation_limits_title()}</span>
			<p class="hint">{m.crew_automation_limits_empty_hint()}</p>
			<div class="field-row">
				<span class="field-label" aria-hidden="true">{m.crew_automation_limits_cooldown()}</span>
				<NumberField
					data-testid="limit-cooldown"
					size="sm"
					width="240px"
					hideLabel
					label={m.crew_automation_limits_cooldown_amount()}
					min={1}
					bind:value={form.cooldownValue}
				>
					{#snippet suffix()}
						<Select
							size="sm"
							width="110px"
							hideLabel
							label={m.crew_automation_limits_cooldown_unit()}
							bind:value={form.cooldownUnit}
							options={UNITS}
						/>
					{/snippet}
				</NumberField>
			</div>
			<div class="field-row">
				<span class="field-label" aria-hidden="true">{m.crew_automation_limits_per_hour()}</span>
				<NumberField
					data-testid="limit-per-hour"
					size="sm"
					width="240px"
					hideLabel
					label={m.crew_automation_limits_per_hour_amount()}
					min={1}
					bind:value={form.maxPerHour}
				></NumberField>
			</div>
			<div class="field-row">
				<span class="field-label" aria-hidden="true">{m.crew_automation_limits_queued()}</span>
				<NumberField
					data-testid="limit-queued"
					size="sm"
					width="240px"
					hideLabel
					label={m.crew_automation_limits_queued_amount()}
					description={form.maxQueued === null
						? form.defaultQueued === null
							? m.crew_automation_limits_queued_default_none()
							: m.crew_automation_limits_queued_default_one()
						: undefined}
					min={1}
					bind:value={form.maxQueued}
				></NumberField>
			</div>
			<p class="hint">{m.crew_automation_limits_queued_hint()}</p>
			{#if form.hasMissedPolicy}
				<div class="field-row">
					<span class="field-label" aria-hidden="true">{m.crew_automation_limits_missed()}</span>
					<Select
						size="sm"
						width="240px"
						hideLabel
						label={m.crew_automation_limits_missed()}
						bind:value={form.missed}
						options={[
							{ value: "run_once", label: m.crew_automation_limits_missed_run_once() },
							{ value: "skip", label: m.crew_automation_limits_missed_skip() },
							{ value: "catch_up", label: m.crew_automation_limits_missed_catch_up() },
						]}
					/>
				</div>
			{/if}
			<Checkbox bind:checked={form.quietOk} label={m.crew_automation_limits_quiet()} />
			<p class="hint">{m.crew_automation_limits_quiet_hint()}</p>
			<Checkbox bind:checked={form.readOnly} label={m.crew_automation_limits_read_only()} />
			<p class="hint">{m.crew_automation_limits_read_only_hint()}</p>
			<Checkbox bind:checked={form.agentMayAsk} label={m.crew_automation_limits_may_ask()} />
			<p class="hint">{m.crew_automation_limits_may_ask_hint()}</p>
			{#if form.agentMayAsk}
				<div class="field-row">
					<span class="field-label" aria-hidden="true">{m.crew_automation_limits_card_timeout()}</span>
					<NumberField
						data-testid="limit-card-timeout"
						size="sm"
						width="240px"
						hideLabel
						label={m.crew_automation_limits_card_timeout_amount()}
						description={form.cardTimeout === null
							? m.crew_automation_limits_card_timeout_default()
							: undefined}
						min={0}
						bind:value={form.cardTimeout}
					></NumberField>
				</div>
				<p class="hint">{m.crew_automation_limits_card_timeout_hint()}</p>
			{/if}
		</div>
	{/if}
</div>

{#snippet code(content: Snippet)}<code>{@render content()}</code>{/snippet}

<style>
	/* ── Fields ─────────────────────────────────────────────────────────────── */
	.fields {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}

	.field-row {
		display: flex;
		align-items: center;
		gap: 12px;
	}

	.field-label {
		width: 140px;
		flex: none;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}

	/* ── Day chips ───────────────────────────────────────────────────────────── */
	.day-chips {
		display: flex;
		gap: 4px;
	}

	.day-chip {
		width: 28px;
		height: 28px;
		border-radius: 50%;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 12px;
		font-weight: 600;
		cursor: pointer;
		display: flex;
		align-items: center;
		justify-content: center;
		transition:
			background 80ms,
			color 80ms,
			border-color 80ms;
	}

	.day-chip.on {
		background: var(--ca-brand-main);
		border-color: var(--ca-brand-main);
		color: var(--ca-surface-base);
	}

	/* ── Presets ─────────────────────────────────────────────────────────────── */
	.presets {
		display: flex;
		gap: 6px;
	}

	.preset-btn {
		font: inherit;
		font-size: 11px;
		padding: 3px 9px;
		border-radius: 5px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: var(--ca-text-secondary);
		cursor: pointer;
		transition:
			background 80ms,
			border-color 80ms,
			color 80ms;
	}

	.preset-btn.active,
	.preset-btn:hover {
		background: color-mix(in oklab, var(--ca-brand-main) 10%, transparent);
		border-color: color-mix(in oklab, var(--ca-brand-main) 35%, transparent);
		color: var(--ca-text-primary);
	}

	/* ── Live sentence ────────────────────────────────────────────────────────── */
	.live-sentence {
		font-size: 13px;
		color: var(--ca-text-primary);
		margin: 0;
		padding: 6px 10px;
		border-radius: 6px;
		background: color-mix(in oklab, var(--ca-brand-main) 6%, var(--ca-surface-sunken));
		border: 0.5px solid color-mix(in oklab, var(--ca-brand-main) 20%, transparent);
	}

	/* ── Custom cron toggle ──────────────────────────────────────────────────── */
	.toggle-cron {
		background: none;
		border: none;
		font: inherit;
		font-size: 11px;
		color: var(--ca-text-secondary);
		cursor: pointer;
		padding: 0;
		text-align: left;
		width: fit-content;
	}

	.toggle-cron:hover {
		color: var(--ca-text-primary);
		text-decoration: underline;
	}

	/* ── Inputs ─────────────────────────────────────────────────────────────── */
	.cron-input,
	.text-input {
		/* As tall as the kit's small Select and NumberField beside them. */
		height: var(--ca-control-height-sm);
		padding: 0 8px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 13px;
		outline: none;
	}

	.cron-input:focus,
	.text-input:focus {
		border-color: var(--ca-focus-ring);
	}

	.cron-input {
		width: 160px;
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
	}

	.text-input {
		flex: 1;
		min-width: 0;
		width: 100%;
	}

	/* ── GitHub events ───────────────────────────────────────────────────────── */
	.field-row.top {
		align-items: flex-start;
	}

	.filters {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 6px;
		flex: 1;
		min-width: 0;
	}

	/* The value drops under the two selects when the dialog is too narrow to give it room to type in. */
	.filter-row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		width: 100%;
	}

	.rule-value {
		flex: 1 1 160px;
		min-width: 0;
	}
	/* A placeholder made of GitHub's values reads as the values it stands for. */
	.rule-value.literal :global(input::placeholder) {
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
	}

	.session-select {
		flex: 1;
		min-width: 0;
		max-width: 340px;
	}

	.check-list {
		display: flex;
		flex-wrap: wrap;
		gap: 6px 14px;
	}

	/* ── Limits ─────────────────────────────────────────────────────────────── */
	.limits {
		display: flex;
		flex-direction: column;
		gap: 10px;
		padding-top: 12px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}

	.limits-title {
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}

	/* ── Hint / token ────────────────────────────────────────────────────────── */
	.hint {
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin: 0;
		line-height: 1.5;
	}

	.hint code {
		font-family: var(--ca-font-mono, monospace);
		font-size: 11.5px;
		color: var(--ca-text-primary);
	}

	.problem {
		margin: 0;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-semantic-warning);
	}

	.token-display.url {
		overflow-wrap: anywhere;
		user-select: all;
		flex: 1;
		min-width: 0;
	}

	.token-display {
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
		color: var(--ca-text-primary);
		background: var(--ca-surface-sunken);
		padding: 2px 6px;
		border-radius: 4px;
	}
</style>
