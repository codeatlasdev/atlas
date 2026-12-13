/**
 * Owns: the runes state of one crewmate chat: composer text and send, inline approvals, folded/dismissed replies,
 * the action-card inputs, scroll-follow / jump-to-present and the Board "focus this task" flash.
 * Components read the fields; nothing here touches the DOM except the thread element it is handed.
 */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { withCommandId } from "#lib/crew/commandId.ts";
import { hostTextLoaded } from "#lib/hostText.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { expandKey, splitUi, withKey } from "./taskView.ts";
import { m } from "#lib/i18n/m.ts";
import { addImages, toSent, type PendingImage } from "#lib/crew/attachments.ts";
import type { CrewmateTask } from "#lib/crew.ts";
import type { ApprovalAnswer } from "#lib/crew/permissionMode.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { appLocale } from "#lib/i18n/locale.svelte.ts";
import { VoiceAnswer } from "#lib/crew/voice/answerSession.svelte.ts";
import { voiceLang, type CardKind, type VerdictView, type VoiceVerdict } from "#lib/crew/voice/answers.ts";
import { Dictation, type Deps as DictationDeps } from "#lib/crew/voice/dictation.svelte.ts";
import { readAloud } from "#lib/crew/voice/readAloud.svelte.ts";
import { Speech } from "#lib/crew/voice/speech.svelte.ts";
import { nativeSpeech } from "#lib/crew/voice/speechNative.ts";
import { newWatch, nextSpoken } from "#lib/crew/voice/spokenTasks.ts";
import { dictationKey } from "#lib/crew/voice/mode.svelte.ts";
import { nativeMic } from "#lib/crew/voice/native.ts";
import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";

/** An approval answered in this view: what was answered and when (ms), so the thread keeps saying it. */
export interface AnsweredApproval extends ApprovalAnswer {
	at: number;
}

/** Host args for a call on the selected crew server ("" is the local hostd). */
function hostArgs(): { host?: string } {
	const hostKey = crew.selected?.hostKey ?? "";
	return hostKey ? { host: hostKey } : {};
}

export class ChatState {
	// composer
	prompt = $state("");
	sending = $state(false);
	composerFocused = $state(false);
	/** Images waiting to go with the next prompt. */
	images = $state<PendingImage[]>([]);
	/** The microphone of the message box: dictation fills `prompt`, never sends it. */
	readonly dictation = new Dictation(this.voiceDeps());
	/** The reply being read aloud (the shell's synthesizer), and the "Speaking" indicator. */
	readonly speech = new Speech({ native: nativeSpeech, lang: () => appLocale(), errorText: errText });
	/** Finished tasks already looked at, so only a reply that finishes while this chat is open is read. */
	private watch = newWatch();
	private watchKey = "";

	// approvals answered in this view (req id -> answer); reset when the selected crewmate changes
	answeredReqs = $state<Record<string, AnsweredApproval>>({});

	// folded / full / dismissed flags of replies, see expandKey
	expandedResults = $state<Set<string>>(new Set());

	// scroll
	threadEl = $state<HTMLElement | null>(null);
	atBottom = $state(true);
	jumpVisible = $state(false);
	/** Task id flashing after a Board card opened it. */
	flashTask = $state<string | null>(null);

	// action cards: taskId -> value (secrets are never logged)
	actionInputs = $state<Record<string, string>>({});
	actionSecrets = $state<Record<string, string>>({});
	/** Images the owner added to a card (a marked screenshot), sent with a retry. */
	actionImages = $state<Record<string, PendingImage[]>>({});
	actionSubmitting = $state<Set<string>>(new Set());
	/** Cards answered in this view while the task still reads `waiting_action` (taskId -> what was answered). */
	answeredActions = $state<Record<string, string>>({});

	/** What every microphone of the chat (the message box, the cards) needs: routed to the selected crewmate at call time. */
	private voiceDeps(): DictationDeps {
		return {
			native: nativeMic,
			call: (cmd, args) => hostCall(cmd, { ...hostArgs(), id: crew.selected?.crewmateId, ...args }),
			status: () => voiceStatus.of(crew.selected?.hostKey ?? ""),
			coded: (code, args) => hostTextLoaded({ code, args, message: code }),
			errorText: errText,
			mode: () => dictationKey.mode,
			now: () => Date.now(),
			later: (fn, ms) => {
				const t = setTimeout(fn, ms);
				return () => clearTimeout(t);
			},
			// The microphone never hears a reply being read aloud.
			onBegin: () => this.speech.stop(),
		};
	}

	// ─── reading replies aloud ─────────────────────────────────────────────

	/** This device reads this crewmate's replies aloud (off unless the person turned it on here). */
	readsAloud(): boolean {
		const sel = crew.selected;
		return !!sel && readAloud.isOn(crewmateKey(sel.hostKey, sel.crewmateId));
	}

	/**
	 * The toggle. On: also ask the crewmate to write a `spoken:` line (`spoken_replies`), unless it already does;
	 * when that is refused the toggle goes back off and says why (reading with no summaries would be a lie).
	 * Off: only this device goes quiet; the crewmate's own flag stays until its settings change it.
	 */
	async setReadAloud(on: boolean): Promise<void> {
		const sel = crew.selected;
		if (!sel) return;
		const key = crewmateKey(sel.hostKey, sel.crewmateId);
		if (!on) {
			readAloud.set(key, false);
			this.speech.stop();
			return;
		}
		readAloud.set(key, true);
		if (crew.selectedCrewmate?.spoken_replies) return;
		try {
			await crew.updateCrewmate(sel.hostKey, sel.crewmateId, { spoken_replies: true });
		} catch (e) {
			readAloud.set(key, false);
			toast.error(errText(e));
		}
	}

	/**
	 * The thread changed: read what just finished (`task.spoken`; empty means nothing). `loading` lists are skipped:
	 * while a crewmate's tasks load, `tasks` may still be the previous crewmate's.
	 */
	onTasks(tasks: CrewmateTask[], loading: boolean): void {
		const sel = crew.selected;
		if (!sel || loading) return;
		const key = crewmateKey(sel.hostKey, sel.crewmateId);
		if (key !== this.watchKey) {
			this.watchKey = key;
			this.watch = newWatch();
		}
		const text = nextSpoken(this.watch, tasks);
		if (text && readAloud.isOn(key)) void this.speech.speak(text);
	}

	// ─── composer ──────────────────────────────────────────────────────────

	/** Send the composer's prompt, with its pending images unless `withImages` is false. A failure keeps both. */
	async send(withImages = true, dictated = this.dictation.dictated): Promise<void> {
		if (!this.prompt.trim() || this.sending) return;
		this.sending = true;
		try {
			const { ui, prompt } = splitUi(this.prompt.trim());
			// A bare `/ui` is not a task (an empty prompt is never useful): say how to use it, send nothing,
			// and leave what was typed in the box.
			if (ui && !prompt) {
				toast.error(m.crew_chat_composer_ui_usage());
				return;
			}
			await crew.sendTask(prompt, withImages ? this.images : [], ui, dictated);
			this.prompt = "";
			this.dictation.draftChanged("");
			if (withImages) this.images = [];
		} catch (e) {
			toast.error(errText(e));
		} finally {
			this.sending = false;
		}
	}

	/** Images from the picker or a paste join the pending ones; each refusal is a toast naming the file. */
	async attach(files: File[]): Promise<void> {
		const r = await addImages(this.images, files);
		this.images = r.images;
		for (const msg of r.errors) toast.error(msg);
	}

	removeImage(index: number): void {
		this.images = this.images.filter((_, i) => i !== index);
	}

	/** Put `text` in the composer and send it (ask option, typed answer, retry). A failure leaves it in the box.
	 *  Images pending for something the user is still typing are not part of an answer or a retry: they stay. */
	sendText(text: string): Promise<void> {
		this.prompt = text;
		// A button's answer or a retry is not what was dictated into the box.
		return this.send(false, false);
	}

	// ─── approvals ─────────────────────────────────────────────────────────

	resetApprovals(): void {
		this.answeredReqs = {};
	}

	async approval(paneKey: string, req: string, answer: ApprovalAnswer): Promise<void> {
		await crew
			.approve(paneKey, req, answer)
			.then(() => {
				this.answeredReqs = { ...this.answeredReqs, [req]: { ...answer, at: Date.now() } };
			})
			.catch((e) => toast.error(errText(e)));
	}

	/** A microphone for a card of this chat: records, transcribes, and hands the transcript to `submit` (hostd decides). */
	voiceAnswer(
		kind: CardKind,
		submit: (transcript: string) => Promise<unknown>,
		onview: (v: VoiceVerdict, view: VerdictView) => void,
	): VoiceAnswer {
		return new VoiceAnswer(this.voiceDeps(), kind, submit, onview);
	}

	/** The whole input of an approval whose event left it out (`agent_approval_input`). */
	approvalInput(paneKey: string, req: string): Promise<unknown> {
		return crew.approvalInput(paneKey, req);
	}

	/** The transcript of an approval, as heard: hostd's rules decide (`agent_approve_voice`); the reply is its verdict. */
	approvalVoice(paneKey: string, req: string, transcript: string): Promise<unknown> {
		return crew.approveVoice(paneKey, req, transcript, voiceLang());
	}

	/** hostd decided an approval from a voice answer: the card leaves its one line, as for a tap. */
	approvedByVoice(req: string, allow: boolean): void {
		this.answeredReqs = { ...this.answeredReqs, [req]: { allow, scope: "once", at: Date.now() } };
	}

	// ─── replies: fold, full text, dismissed ask ────────────────────────────

	setExpanded(key: string, on: boolean): void {
		this.expandedResults = withKey(this.expandedResults, key, on);
	}

	isDismissed(taskId: string): boolean {
		return this.expandedResults.has(expandKey.dismissed(taskId));
	}

	// ─── action cards ──────────────────────────────────────────────────────

	async answerAction(taskId: string, crewmateId: string, value: string): Promise<void> {
		this.actionSubmitting = withKey(this.actionSubmitting, taskId, true);
		try {
			// A marked screenshot belongs to a new attempt: only a retry carries it (hostd refuses it on an
			// override), and it goes the way a task's images go (inline, or uploaded in pieces).
			const images = value === "retry" ? (this.actionImages[taskId] ?? []) : [];
			const route = { ...hostArgs(), id: crewmateId };
			const attachments = await toSent(
				images,
				(cmd, args) => hostCall(cmd, args),
				() => crypto.randomUUID(),
				route,
			);
			// A card takes one answer, so its task names the action (never the value: it can be a secret). A retry after
			// a lost reply carries the same id and hostd resumes the task once.
			await withCommandId(`action:${route.host ?? ""}:${crewmateId}:${taskId}`, (command_id) =>
				hostCall("crewmate_action_answer", { ...route, task: taskId, value, attachments, command_id }),
			);
			this.settleAction(taskId, value);
		} catch (e) {
			// A refused answer (the task already got one, or ended) is said, not swallowed: the card stays as it was.
			toast.error(errText(e));
		} finally {
			this.actionSubmitting = withKey(this.actionSubmitting, taskId, false);
		}
	}

	/** The transcript of a choice card, as heard (`crewmate_action_answer_voice`); the reply is hostd's verdict. */
	actionVoice(taskId: string, crewmateId: string, transcript: string): Promise<unknown> {
		return hostCall("crewmate_action_answer_voice", {
			...hostArgs(),
			id: crewmateId,
			task: taskId,
			transcript,
			lang: voiceLang(),
		});
	}

	/** The card of `taskId` was answered with `value`: remember it and drop what was typed for it. */
	settleAction(taskId: string, value: string): void {
		// hostd moves the task off `waiting_action` itself, and an older hostd (alpha.26 and before) leaves it
		// there for the whole follow-up turn and answers `{}` to a second click it drops: the card of an answered
		// task is hidden here until the task changes state (`TaskMessage`), so that second click cannot happen.
		this.answeredActions = { ...this.answeredActions, [taskId]: value };
		const i = { ...this.actionInputs };
		delete i[taskId];
		this.actionInputs = i;
		const s = { ...this.actionSecrets };
		delete s[taskId];
		this.actionSecrets = s;
		const imgs = { ...this.actionImages };
		delete imgs[taskId];
		this.actionImages = imgs;
	}

	/** Images from the picker or a paste join the ones waiting on this task's card; each refusal is a toast. */
	async attachToAction(taskId: string, files: File[]): Promise<void> {
		const r = await addImages(this.actionImages[taskId] ?? [], files);
		this.actionImages = { ...this.actionImages, [taskId]: r.images };
		for (const msg of r.errors) toast.error(msg);
	}

	removeActionImage(taskId: string, index: number): void {
		this.actionImages = {
			...this.actionImages,
			[taskId]: (this.actionImages[taskId] ?? []).filter((_, i) => i !== index),
		};
	}

	async cancelAction(taskId: string, crewmateId: string): Promise<void> {
		await withCommandId(`cancel:${crewmateId}:${taskId}`, (command_id) =>
			hostCall("crewmate_cancel", { ...hostArgs(), id: crewmateId, task: taskId, command_id }),
		).catch((e) => toast.error(errText(e)));
	}

	/** The task is no longer parked: the local note that its card was answered has done its job. */
	forgetAnswered(taskId: string): void {
		if (!(taskId in this.answeredActions)) return;
		const rest = { ...this.answeredActions };
		delete rest[taskId];
		this.answeredActions = rest;
	}

	// ─── scroll ────────────────────────────────────────────────────────────

	onThreadScroll(): void {
		if (!this.threadEl) return;
		const { scrollTop, scrollHeight, clientHeight } = this.threadEl;
		this.atBottom = scrollHeight - scrollTop - clientHeight < 60;
		this.jumpVisible = !this.atBottom;
	}

	jumpToBottom(): void {
		this.threadEl?.scrollTo({ top: this.threadEl.scrollHeight, behavior: "smooth" });
	}

	/**
	 * Stick to the bottom when new tasks arrive, unless a Board card asked for one task (that wins). `now`
	 * scrolls in the same frame (a thread that just mounted must not paint at the top first).
	 */
	followBottom(now = false): void {
		if (crew.focusTask) return;
		const el = this.threadEl;
		if (!this.atBottom || !el) return;
		if (now) el.scrollTop = el.scrollHeight;
		else setTimeout(() => this.threadEl?.scrollTo({ top: this.threadEl.scrollHeight }), 0);
	}

	/**
	 * Opened from a Board card: scroll to that task once it is rendered, and flash it so the eye finds it.
	 * `taskIds` are the ids in the thread, oldest first.
	 */
	focusRequestedTask(taskIds: string[]): void {
		const id = crew.focusTask;
		if (!id || !this.threadEl) return;
		if (!taskIds.includes(id)) {
			// Loaded and still not there (older than the chat's window): give up, or the chat would stop following new
			// messages, since the stick-to-bottom effect waits while a focus is pending.
			if (!crew.tasksLoading && taskIds.length > 0) crew.focusTask = null;
			return;
		}
		// Not "at the bottom" any more: clearing focusTask re-runs the stick-to-bottom effect, which put the
		// thread straight back at the end.
		this.atBottom = false;
		requestAnimationFrame(() => {
			this.threadEl?.querySelector(`[data-task-id="${CSS.escape(id)}"]`)?.scrollIntoView({ block: "center" });
			this.flashTask = id;
			crew.focusTask = null;
			setTimeout(() => this.flashTask === id && (this.flashTask = null), 1600);
		});
	}
}
