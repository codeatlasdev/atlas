<!--
  The fields of the chosen trigger kind in the add / edit automation dialog (schedule builder or cron, interval,
  GitHub, file, after-crewmate, service, webhook). State is the AutomationForm the dialog owns.
-->
<script lang="ts">
	import { Button, NumberField, Select, toast } from "@codeatlasdev/ui";
	import { Check, Copy } from "@lucide/svelte";
	import type { Trigger } from "#lib/crew.ts";
	import { webhookUrl } from "#lib/crew/automations.ts";
	import { sessionOptions } from "#lib/crew/profile/sessionOptions.ts";
	import { FILTER_FIELDS, type AutomationForm } from "#lib/crew/automation/automationForm.svelte.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";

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
	});
	const OP_LABELS = $derived<Record<string, string>>({
		any_of: m.crew_automation_filters_op_any_of(),
		none_of: m.crew_automation_filters_op_none_of(),
		is_one_of: m.crew_automation_filters_op_is_one_of(),
		contains: m.crew_automation_filters_op_contains(),
		starts_with: m.crew_automation_filters_op_starts_with(),
		is: m.crew_automation_filters_op_is(),
	});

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
				<label class="field-label" for="schedule-time">{m.crew_automation_fields_time()}</label>
				<input
					id="schedule-time"
					class="time-input"
					type="time"
					value={`${String(form.scheduleHour).padStart(2, "0")}:${String(form.scheduleMinute).padStart(2, "0")}`}
					onchange={(e) => {
						const [h, min] = (e.currentTarget as HTMLInputElement).value.split(":").map(Number);
						if (!isNaN(h) && !isNaN(min)) {
							form.scheduleHour = h;
							form.scheduleMinute = min;
						}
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
			<label class="field-label" for="interval-val">{m.crew_automation_fields_every()}</label>
			<div class="inline-row">
				<input
					id="interval-val"
					class="num-input"
					type="number"
					min="1"
					bind:value={form.intervalValue}
					aria-label={m.crew_automation_fields_interval_amount()}
				/>
				<select
					class="unit-select"
					bind:value={form.intervalUnit}
					aria-label={m.crew_automation_fields_interval_unit()}
				>
					<option value="minutes">{m.crew_automation_fields_unit_minutes()}</option>
					<option value="hours">{m.crew_automation_fields_unit_hours()}</option>
					<option value="days">{m.crew_automation_fields_unit_days()}</option>
				</select>
			</div>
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
					<label class="check-item">
						<input
							type="checkbox"
							checked={form.githubEvents.has(ev.ev)}
							onchange={(e) => form.toggleGithubEvent(ev.ev, (e.currentTarget as HTMLInputElement).checked)}
							aria-label={ev.label}
						/>
						{ev.label}
					</label>
				{/each}
			</div>
		</div>
		{#if form.problem === "events"}<p class="problem" role="status">
				{m.crew_automation_problem_events()}
			</p>{/if}
		{#if form.githubEvents.has("ci_failed") || form.githubEvents.has("ci_passed")}
			<p class="hint">{m.crew_automation_fields_ci_poll_hint()}</p>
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
						<select
							class="unit-select"
							value={row.field}
							aria-label={m.crew_automation_fields_filters()}
							onchange={(e) => form.setFilterField(i, (e.currentTarget as HTMLSelectElement).value)}
						>
							{#each Object.keys(FILTER_FIELDS) as f}
								<option value={f}>{FILTER_LABELS[f]}</option>
							{/each}
						</select>
						<select class="unit-select" bind:value={row.op} aria-label={m.crew_automation_fields_filters()}>
							{#each FILTER_FIELDS[row.field] ?? [row.op] as op}
								<option value={op}>{OP_LABELS[op] ?? op}</option>
							{/each}
						</select>
						<input
							class="text-input"
							bind:value={row.value}
							placeholder={row.field === "draft" ? "false" : m.crew_automation_filters_value_placeholder()}
							autocomplete="off"
							aria-label={m.crew_automation_fields_filters()}
							aria-invalid={form.problem === "filters" && !row.value.trim()}
						/>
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
			<label class="field-label" for="crewmate-from">{m.crew_automation_fields_source_crewmate()}</label>
			<select
				id="crewmate-from"
				class="text-input"
				bind:value={form.crewmateChainFrom}
				disabled={crewmates.length === 0}
				aria-invalid={form.problem === "crewmate"}
			>
				<option value="" disabled>{m.crew_automation_fields_choose_crewmate()}</option>
				{#each crewmates as c (c.id)}
					<option value={c.id}>{c.name}</option>
				{/each}
			</select>
		</div>
		{#if crewmates.length === 0}
			<p class="problem" role="status">{m.crew_automation_problem_no_other_crewmate()}</p>
		{:else if form.problem === "crewmate"}
			<p class="problem" role="status">{m.crew_automation_problem_crewmate()}</p>
		{/if}
		<div class="field-row">
			<label class="field-label" for="crewmate-on">{m.crew_automation_fields_when()}</label>
			<select
				id="crewmate-on"
				class="unit-select"
				bind:value={form.crewmateChainOn}
				aria-label={m.crew_automation_fields_when_to_trigger()}
			>
				<option value="done">{m.crew_automation_fields_finishes()}</option>
				<option value="failed">{m.crew_automation_fields_fails()}</option>
			</select>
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
			<label class="field-label" for="svc-on">{m.crew_automation_fields_when()}</label>
			<select
				id="svc-on"
				class="unit-select"
				bind:value={form.serviceOn}
				aria-label={m.crew_automation_fields_when_to_trigger()}
			>
				<option value="failed">{m.crew_automation_fields_fails()}</option>
				<option value="recovered">{m.crew_automation_fields_recovers()}</option>
			</select>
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
			<div class="field-row">
				<label class="field-label wide" for="limit-cooldown">{m.crew_automation_limits_cooldown()}</label>
				<div class="inline-row">
					<input
						id="limit-cooldown"
						class="num-input"
						type="number"
						min="1"
						placeholder={m.crew_automation_limits_none()}
						bind:value={form.cooldownValue}
						aria-label={m.crew_automation_limits_cooldown_amount()}
					/>
					<select
						class="unit-select"
						bind:value={form.cooldownUnit}
						aria-label={m.crew_automation_limits_cooldown_unit()}
					>
						<option value="minutes">{m.crew_automation_fields_unit_minutes()}</option>
						<option value="hours">{m.crew_automation_fields_unit_hours()}</option>
						<option value="days">{m.crew_automation_fields_unit_days()}</option>
					</select>
				</div>
			</div>
			<div class="field-row">
				<label class="field-label wide" for="limit-per-hour">{m.crew_automation_limits_per_hour()}</label>
				<input
					id="limit-per-hour"
					class="num-input"
					type="number"
					min="1"
					placeholder={m.crew_automation_limits_none()}
					bind:value={form.maxPerHour}
					aria-label={m.crew_automation_limits_per_hour_amount()}
				/>
			</div>
			<div class="field-row">
				<label class="field-label wide" for="limit-queued">{m.crew_automation_limits_queued()}</label>
				<input
					id="limit-queued"
					class="num-input"
					type="number"
					min="1"
					placeholder={form.defaultQueued === null
						? m.crew_automation_limits_queued_default_none()
						: m.crew_automation_limits_queued_default_one()}
					bind:value={form.maxQueued}
					aria-label={m.crew_automation_limits_queued_amount()}
				/>
			</div>
			<p class="hint">{m.crew_automation_limits_queued_hint()}</p>
			{#if form.hasMissedPolicy}
				<div class="field-row">
					<label class="field-label wide" for="limit-missed">{m.crew_automation_limits_missed()}</label>
					<select id="limit-missed" class="unit-select wide-select" bind:value={form.missed}>
						<option value="run_once">{m.crew_automation_limits_missed_run_once()}</option>
						<option value="skip">{m.crew_automation_limits_missed_skip()}</option>
						<option value="catch_up">{m.crew_automation_limits_missed_catch_up()}</option>
					</select>
				</div>
			{/if}
			<label class="check-item">
				<input type="checkbox" bind:checked={form.quietOk} />
				{m.crew_automation_limits_quiet()}
			</label>
			<p class="hint">{m.crew_automation_limits_quiet_hint()}</p>
			<label class="check-item">
				<input type="checkbox" bind:checked={form.agentMayAsk} />
				{m.crew_automation_limits_may_ask()}
			</label>
			<p class="hint">{m.crew_automation_limits_may_ask_hint()}</p>
			{#if form.agentMayAsk}
				<div class="field-row">
					<label class="field-label wide" for="limit-card-timeout">
						{m.crew_automation_limits_card_timeout()}
					</label>
					<input
						id="limit-card-timeout"
						class="num-input"
						type="number"
						min="0"
						placeholder={m.crew_automation_limits_card_timeout_default()}
						bind:value={form.cardTimeout}
						aria-label={m.crew_automation_limits_card_timeout_amount()}
					/>
				</div>
				<p class="hint">{m.crew_automation_limits_card_timeout_hint()}</p>
			{/if}
		</div>
	{/if}
</div>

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
		width: 80px;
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
	.time-input,
	.cron-input,
	.num-input,
	.text-input,
	.unit-select {
		height: 32px;
		padding: 0 8px;
		border-radius: 7px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 13px;
		outline: none;
	}

	.time-input:focus,
	.cron-input:focus,
	.num-input:focus,
	.text-input:focus,
	.unit-select:focus {
		border-color: var(--ca-action-focus);
	}

	.time-input {
		width: 120px;
	}

	.cron-input {
		width: 160px;
		font-family: var(--ca-font-mono, monospace);
		font-size: 12px;
	}

	.num-input {
		width: 72px;
	}

	.text-input {
		flex: 1;
		min-width: 0;
		width: 100%;
	}

	.unit-select {
		appearance: none;
		padding-right: 28px;
		background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='12' viewBox='0 0 24 24' fill='none' stroke='%239aa3b5' stroke-width='2.5' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='m6 9 6 6 6-6'/%3E%3C/svg%3E");
		background-repeat: no-repeat;
		background-position: right 8px center;
		cursor: pointer;
	}

	.inline-row {
		display: flex;
		align-items: center;
		gap: 6px;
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

	.filter-row {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
	}

	.check-list {
		display: flex;
		flex-wrap: wrap;
		gap: 6px 14px;
	}

	.check-item {
		display: flex;
		align-items: center;
		gap: 5px;
		font-size: 12px;
		color: var(--ca-text-primary);
		cursor: pointer;
	}

	.session-select {
		flex: 1;
		min-width: 0;
		max-width: 340px;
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

	.field-label.wide {
		width: 140px;
	}

	.wide-select {
		width: 240px;
	}

	/* ── Hint / token ────────────────────────────────────────────────────────── */
	.hint {
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin: 0;
		line-height: 1.5;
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
