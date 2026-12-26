<script lang="ts">
	/**
	 * ApprovalPrompt — the inline "Wants to run <tool>" bubble under the running task while the crewmate waits for the
	 * user's permission: Allow once (primary), Allow for this task, Deny, and an optional note that reaches the agent.
	 * A call a rail held (a protected path, a task from GitHub or a webhook) says so and offers no task grant. Once
	 * answered it leaves one line saying what was answered (and the thread keeps it as a row of its own). Keys, while
	 * focus is in the prompt: Esc denies, except in the note, where it only leaves the field (a person who presses it to
	 * stop typing has not decided anything); Cmd/Ctrl+Enter allows once (also from the note field).
	 */
	import { Check, X } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import type { PendingApproval } from "#lib/crew.ts";
	import { embedIn, msgIn } from "#lib/crew/motion.ts";
	import {
		COMMENT_MAX,
		canGrantForTask,
		makeAnswer,
		railText,
		type ApprovalAnswer,
	} from "#lib/crew/permissionMode.ts";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import { fmtTime, formatApprovalInput, inputOmitted, moreBelow } from "./taskView.ts";
	import { answeredLine } from "./answeredBy.ts";
	import { approvalHeadline } from "./approvalHeadline.ts";
	import { errText } from "#lib/api.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import type { AnsweredApproval, ChatState } from "./chat.svelte.ts";
	import VoiceMic from "./VoiceMic.svelte";
	import { ruleText } from "./ruleText.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		approval: PendingApproval;
		/** What was answered in this view, and when (ms); absent while the prompt is open. */
		answered?: AnsweredApproval;
		/** The crewmate's name, for the note's label. */
		name: string;
		onanswer: (paneKey: string, req: string, answer: ApprovalAnswer) => void;
		/** With the chat the prompt has a microphone: a spoken answer goes to hostd, which decides what it means. */
		chat?: ChatState;
		hostKey?: string;
	}

	let { approval: pa, answered, name, onanswer, chat, hostKey = "" }: Props = $props();

	// The note is a draft of the chat, under its request; a prompt with no chat (none in the app) holds its own.
	const ownDrafts = $state<Record<string, string | undefined>>({});
	const drafts = $derived(chat?.cardDrafts ?? ownDrafts);
	const noteKey = $derived(`approval:${pa.req}`);
	const note = $derived(drafts[noteKey] ?? "");
	/** The wording of a held merge's failed conditions (#1325): a card that has none never loads it. */
	let conditionWords = $state<typeof import("./mergeConditions.ts")>();
	$effect(() => {
		if (pa.rule?.conditions?.some((c) => c.failed?.length) && !conditionWords) {
			void import("./mergeConditions.ts").then((words) => (conditionWords = words));
		}
	});
	/**
	 * A call whose input did not fit in the event (`tool_input_omitted`, hostd's own field) has its whole input read from hostd
	 * here, and Allow stays off until it is on screen: nobody allows what they have not been shown. Deny never waits.
	 */
	const omitted = $derived(inputOmitted(pa.tool_input_omitted));
	let loaded = $state<{ req: string; input: unknown } | undefined>();
	let loadError = $state<{ req: string; text: string } | undefined>();
	let attempt = $state(0);
	$effect(() => {
		const req = pa.req;
		void attempt;
		if (!omitted || !chat) return;
		let stale = false;
		chat
			.approvalInput(pa.pane_key, req)
			.then((input) => {
				if (!stale) loaded = { req, input };
			})
			.catch((e) => {
				if (!stale) loadError = { req, text: errText(e) };
			});
		return () => {
			stale = true;
		};
	});
	const full = $derived(loaded?.req === pa.req ? loaded : undefined);
	/** What the box shows: every argument of the input, whole when it was read from hostd, else the one the event carries. */
	const shown = $derived(formatApprovalInput(pa.tool_name ?? "", omitted ? full?.input : pa.tool_input));
	/** The scrolling box of the input, and whether more of it is below what is visible: the cue says to scroll. */
	let box = $state<HTMLElement | undefined>();
	let more = $state(false);
	const measure = () => (more = !!box && moreBelow(box));
	$effect(() => {
		void shown;
		if (!box) return;
		measure();
		if (typeof ResizeObserver === "undefined") return;
		const ro = new ResizeObserver(measure);
		ro.observe(box);
		return () => ro.disconnect();
	});
	/**
	 * The call in plain words, for the calls that have one. Not for an input that was left out of the event: Allow waits for
	 * the whole input to be on screen, and a line read from a part of it would stand in for what the person has not seen.
	 */
	const headline = $derived(omitted ? null : approvalHeadline(pa.tool_name ?? "", pa.tool_input));
	const failed = $derived(loadError?.req === pa.req ? loadError : undefined);
	/** Why nothing can be answered here: this computer's device on the server may not answer approvals (`null`: it may). */
	const noApprove = $derived(crew.scopeReason(hostKey, "approve"));
	const canAllow = $derived((!omitted || full !== undefined) && noApprove === null);
	/**
	 * Only the transcript leaves (`agent_approve_voice`). A verdict that decided closes the prompt; a `comment`
	 * becomes the note for the person to confirm with a tap; anything else says why and decides nothing.
	 */
	// svelte-ignore state_referenced_locally (the chat of a prompt never changes; the prompt itself is read at each use)
	const voice = chat?.voiceAnswer(
		"approval",
		(transcript) => chat.approvalVoice(pa.pane_key, pa.req, transcript),
		(_, view) => {
			if (view.decided && "allow" in view.decided) chat.approvedByVoice(pa.req, view.decided.allow);
			else if (view.note) drafts[noteKey] = view.note.slice(0, COMMENT_MAX);
		},
	);
	const answer = (allow: boolean, scope: "once" | "task" = "once") =>
		// Only an Allow of an input that is on screen names its digest: hostd refuses one that does not.
		noApprove === null &&
		onanswer(
			pa.pane_key,
			pa.req,
			makeAnswer(allow, scope, note, pa.action_hash, full ? omitted?.sha256 : undefined),
		);

	function onkeydown(e: KeyboardEvent) {
		if (e.defaultPrevented || e.isComposing) return;
		// While the microphone is on, Escape stops it (and forgets what was said); it never denies.
		if (e.key === "Escape" && voice?.busy) {
			e.preventDefault();
			voice.cancel();
			return;
		}
		if (e.key === "Enter" && primaryKey(e) && !e.altKey && !e.shiftKey) {
			e.preventDefault();
			if (canAllow) answer(true);
		} else if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
			e.preventDefault();
			// Out of the note, never a denial.
			if (e.target instanceof HTMLInputElement) e.target.blur();
			else answer(false);
		}
	}

	const answeredText = $derived(
		answered?.by
			? answeredLine(
					{ allow: answered.allow, by: answered.by, device: answered.device },
					fmtTime(answered.at),
				)
			: answered
				? !answered.allow
					? m.crew_permission_answered_denied({ time: fmtTime(answered.at) })
					: answered.scope === "task"
						? m.crew_permission_answered_task({ time: fmtTime(answered.at) })
						: m.crew_permission_answered_once({ time: fmtTime(answered.at) })
				: "",
	);
</script>

{#snippet inputBox()}
	<pre class="approval-input approval-input-large" bind:this={box} onscroll={measure}>{shown}</pre>
	{#if more}
		<div class="approval-more">{m.crew_chat_approval_input_more()}</div>
	{/if}
{/snippet}

{#if answered}
	<div class="approval-answered" in:msgIn>
		{#if answered.allow}<Check size={12} aria-hidden="true" />{:else}<X size={12} aria-hidden="true" />{/if}
		{answeredText}
	</div>
{:else}
	<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
	<div class="approval-bubble" role="alert" in:embedIn {onkeydown}>
		{#if headline}
			<div class="approval-tool approval-headline">{headline}</div>
			<details class="approval-raw">
				<summary>{m.common_details()}</summary>
				<div class="approval-tool">
					{m.crew_chat_approval_prompt_wants_to_run()} <strong>{pa.tool_name}</strong>
				</div>
				{@render inputBox()}
			</details>
		{:else}
			<div class="approval-tool">
				{m.crew_chat_approval_prompt_wants_to_run()} <strong>{pa.tool_name}</strong>
			</div>
		{/if}
		{#if omitted}
			<div class="approval-rail">
				{m.crew_chat_approval_input_large({ bytes: omitted.bytes, digest: omitted.sha256.slice(0, 12) })}
			</div>
			{#if full}
				{@render inputBox()}
			{:else if failed}
				<div class="approval-rail">{m.crew_chat_approval_input_failed()}</div>
				<Button size="sm" variant="ghost" onclick={() => ((loadError = undefined), attempt++)}>
					{m.crew_chat_approval_input_retry()}
				</Button>
			{:else}
				<div class="approval-rail">{m.crew_chat_approval_input_loading()}</div>
			{/if}
		{:else if !headline}
			{@render inputBox()}
		{/if}
		{#if pa.rail}
			<div class="approval-rail">{railText(pa.rail)}</div>
		{/if}
		{#if pa.rule}
			{@const words = ruleText(pa.rule)}
			<div class="approval-rail">{m.crew_permission_held_by_rule({ rule: words.label })}</div>
			{#if words.reason}
				<div class="approval-rail approval-rule-reason">{words.reason}</div>
			{/if}
			{#each conditionWords?.failedConditionLines(pa.rule.conditions) ?? [] as line}
				<div class="approval-rail approval-condition">{line}</div>
			{/each}
		{/if}
		{#if pa.reasked_after_restart}
			<div class="approval-rail">{m.crew_permission_reasked()}</div>
		{/if}
		{#if pa.suspended}
			<div class="approval-rail">
				{m.crew_permission_suspended({
					time: pa.expires_at ? dateTime(pa.expires_at * 1000) : "-",
				})}
			</div>
		{/if}
		<!-- The note and its microphone are one row: alone on a line of its own the button read as a stray control. -->
		<div class="approval-note-row">
			<input
				class="approval-note"
				type="text"
				maxlength="2000"
				bind:value={() => note, (v) => (drafts[noteKey] = v)}
				aria-label={m.crew_permission_comment_label({ name })}
				placeholder={m.crew_permission_comment_placeholder()}
			/>
			{#if voice}
				<div class="approval-voice">
					<VoiceMic session={voice} unsupported={!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey)} />
				</div>
			{/if}
		</div>
		{#if noApprove}<p class="approval-off" role="note">{noApprove}</p>{/if}
		<div class="approval-btns">
			<Button
				size="sm"
				onclick={() => answer(true)}
				disabled={!canAllow}
				title={m.crew_permission_allow_once_title({ key: kbd("cmd-enter") })}
			>
				{m.crew_permission_allow_once()}
			</Button>
			{#if canGrantForTask(pa)}
				<Button size="sm" variant="ghost" onclick={() => answer(true, "task")} disabled={!canAllow}>
					{m.crew_permission_allow_task()}
				</Button>
			{/if}
			<Button
				size="sm"
				variant="ghost"
				onclick={() => answer(false)}
				disabled={noApprove !== null}
				title={m.crew_permission_deny_title({ key: kbd("escape") })}
			>
				{m.crew_permission_deny()}
			</Button>
		</div>
	</div>
{/if}

<style>
	.approval-off {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-muted, #888);
	}
	.approval-bubble {
		max-width: 72%;
		padding: 10px 14px;
		border-radius: 18px;
		border-bottom-left-radius: 4px;
		background: color-mix(in oklab, var(--ca-semantic-warning) 10%, var(--ca-surface-sunken));
		border: 0.5px solid color-mix(in oklab, var(--ca-semantic-warning) 30%, transparent);
		font-size: 13px;
	}
	.approval-tool {
		font-weight: 600;
		margin-bottom: 6px;
	}
	.approval-raw summary {
		font-size: 12px;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.approval-raw[open] .approval-tool {
		margin-top: 6px;
	}
	.approval-headline {
		word-break: break-word;
	}
	.approval-rule-reason {
		margin-top: -2px;
	}
	.approval-input {
		font-family: var(--ca-font-mono, monospace);
		font-size: 11px;
		background: color-mix(in oklab, var(--ca-outline-subtle) 40%, transparent);
		border-radius: 6px;
		padding: 6px 8px;
		margin: 6px 0;
		white-space: pre-wrap;
		word-break: break-all;
	}
	/* The whole input of a call: a box of its own that scrolls, so Allow and Deny stay in reach however many arguments it has. */
	.approval-input-large {
		max-height: 40vh;
		overflow: auto;
	}
	.approval-more {
		font-size: 11px;
		color: var(--ca-text-secondary);
		margin: -2px 0 4px;
	}
	.approval-rail {
		font-size: 12px;
		color: color-mix(in oklab, var(--ca-semantic-warning) 80%, var(--ca-text-primary));
		margin: 4px 0;
	}
	.approval-note-row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		margin-top: 6px;
	}
	.approval-note {
		flex: 1;
		min-width: 0;
		box-sizing: border-box;
		padding: 5px 8px;
		border-radius: 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: color-mix(in oklab, var(--ca-surface-raised, var(--ca-surface-base)) 80%, transparent);
		color: var(--ca-text-primary);
		font: inherit;
		font-size: 12px;
	}
	.approval-note:focus-visible {
		outline: 2px solid color-mix(in oklab, var(--crew, var(--ca-brand-main)) 60%, transparent);
		outline-offset: 1px;
	}
	.approval-voice {
		margin-top: 8px;
	}
	.approval-btns {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		margin-top: 8px;
	}
	.approval-answered {
		font-size: 12px;
		color: var(--ca-text-secondary);
		padding: 2px 4px;
		margin-top: 2px;
	}
</style>
