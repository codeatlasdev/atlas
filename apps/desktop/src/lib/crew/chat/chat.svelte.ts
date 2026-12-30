/**
 * Owns: the runes state of one crewmate chat: composer text and send (a draft per crewmate, an answer to a live
 * question, Stop), answers to held calls, folded replies, the action-card inputs, scroll-follow / jump-to-present and the
 * Board "focus this task" flash.
 * Components read the fields; nothing here touches the DOM except the thread element it is handed.
 */
import { tick } from "svelte";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { b64bytes, b64encode } from "#lib/b64.ts";
import { hostCall } from "#lib/host.ts";
import { withCommandId } from "#lib/crew/commandId.ts";
import { hostTextLoaded } from "#lib/hostText.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { expandKey, splitReadOnly, splitUi, withKey } from "./taskView.ts";
import { m } from "#lib/i18n/m.ts";
import { addImages, MAX_ATTACHMENTS, toSent, type PendingImage } from "#lib/crew/attachments.ts";
import type Composer from "#lib/chat/Composer.svelte";
import { loadDraft, saveDraft, type Attachment } from "#lib/chat/draft.ts";
import { cachedAttachment } from "#lib/crew/attachmentCache.ts";
import { newSettled, nextSettled, replyLine } from "./settled.ts";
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
	/** Who answered, when it was another person (`answered_by` of hostd's `agent_approval_done`): the card says so. */
	by?: string;
	/** From where they answered (`answered_by.device`), when hostd says. */
	device?: import("./authors.ts").Device;
}

/** A message on its way to the crewmate, shown in the thread as the person's bubble until hostd has made the task. */
export interface PendingSend {
	id: string;
	prompt: string;
	/** The images that go with it, by name. */
	images: { name: string; mime: string; bytes: number }[];
	state: "sending" | "failed";
	/** Why it did not go (the state is "failed"). */
	error?: string;
}

/** What a pending message needs to be sent again: where it goes and everything that goes with it. */
interface Outbox {
	to: { hostKey: string; crewmateId: string };
	images: PendingImage[];
	ui: boolean;
	dictated: boolean;
	/** The finished task it continues (`crewmate_task {follow_up_of}`). */
	followUpOf?: string;
	/** It only looks (`crewmate_task {read_only}`). */
	readOnly: boolean;
	/** `after`: it is work, whatever a busy crewmate answers to it. */
	route?: "after" | undefined;
}

/** Host args for a call on the selected crew server ("" is the local hostd). */
function hostArgs(): { host?: string } {
	const hostKey = crew.selected?.hostKey ?? "";
	return hostKey ? { host: hostKey } : {};
}

/** A task's words as the box takes them back: its `/ui` and `/readonly` marks written out. */
function marked(prompt: string, ui: boolean, readOnly: boolean): string {
	return `${ui ? "/ui " : ""}${readOnly ? "/readonly " : ""}${prompt}`;
}

/** The task a message continues, as the box names it: its own title or its first line, whole (the box clips it to its width). */
function followOf(t: CrewmateTask): { id: string; label: string } {
	return { id: t.id, label: (t.title || t.prompt).trim().split("\n")[0] };
}

/** A picture of the box (a data URL) as the bytes hostd takes. */
function toImage(a: Attachment): PendingImage {
	const comma = a.url.indexOf(",");
	return {
		name: a.name,
		mime: a.url.slice(5, a.url.indexOf(";")),
		bytes: b64bytes(a.url.slice(comma + 1)),
	};
}

function toAttachment(image: PendingImage): Attachment {
	const url = `data:${image.mime};base64,${b64encode(image.bytes)}`;
	return { id: crypto.randomUUID(), name: image.name, url };
}

/** The key the message box keeps a crewmate's draft under. */
export const draftOf = (crewmate: string) => `crew:${crewmate}`;

export class ChatState {
	/** The message box, while the chat is on screen. Its draft and pictures are the shared chat's (`draft.ts`). */
	box = $state.raw<ReturnType<typeof Composer>>();
	/** The finished task the next message continues (the "Follow up" of its card): hostd starts it from that task's work. */
	followUp = $state<{ id: string; label: string } | null>(null);
	/** The next message only looks (the composer's "Read-only" switch): hostd refuses every call that writes or reaches outside. Back off after a send. */
	readOnly = $state(false);
	/** Crewmates whose draft holds dictated words. */
	private dictatedDrafts = new Set<string>();
	/** The crewmate the box belongs to; null until the first one opens. */
	private draftKey: string | null = null;
	/** Answers picked or typed here to a crewmate's question (ask id -> what was sent), until hostd's task says it. */
	sentAnswers = $state<Record<string, { kind: "key" | "text"; value: string }>>({});
	/** Tasks a Stop was sent for. */
	private stopping = $state<Set<string>>(new Set());
	/** The microphone of the message box: dictation fills `prompt`, never sends it. */
	readonly dictation = new Dictation(this.voiceDeps());
	/** The reply being read aloud (the shell's synthesizer), and the "Speaking" indicator. */
	readonly speech = new Speech({ native: nativeSpeech, lang: () => appLocale(), errorText: errText });
	/** Finished tasks already looked at, so only a reply that finishes while this chat is open is read. */
	private watch = newWatch();
	private watchKey = "";
	/** The same chat for a screen reader: which replies settled while it was open. */
	private settled = newSettled();
	/** What the thread tells a screen reader: a reply that just settled, nothing while it streams. */
	announcement = $state("");

	/** Every message sent from this chat and not yet a task, of every crewmate (`pending` is the open one's). */
	private outgoing = $state<(PendingSend & { key: string })[]>([]);
	private outbox = new Map<string, Outbox>();
	/** Sends go to hostd one after the other, in the order they were typed. */
	private lines = new Map<string, Promise<void>>();

	// approvals answered in this view (req id -> answer); reset when the selected crewmate changes
	answeredReqs = $state<Record<string, AnsweredApproval>>({});
	/** Why the last answer to a card did not arrive (request or ask id): the card stays and says it. */
	failures = $state<Record<string, string | undefined>>({});
	/** The whole input of a held call whose event left it out (request id), or why it could not be read. */
	wholeInputs = $state<Record<string, { input?: unknown; failed?: boolean } | undefined>>({});

	// folded / full flags of replies, see expandKey
	expandedResults = $state<Set<string>>(new Set());

	/**
	 * Words typed in a card that is not answered yet (`ask:<ask id>`, `choose:<task>`): they survive
	 * leaving the screen, as the composer's draft does, and go with the answer.
	 */
	cardDrafts = $state<Record<string, string | undefined>>({});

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
			this.settled = newSettled();
			this.announcement = "";
		}
		const text = nextSpoken(this.watch, tasks);
		if (text && readAloud.isOn(key)) void this.speech.speak(text);
		const done = nextSettled(this.settled, tasks);
		if (done) {
			const name = crew.selectedCrewmate?.name ?? "";
			this.announcement =
				done.state === "done"
					? m.crew_conv_announce_replied({ name, reply: replyLine(done) })
					: m.crew_conv_announce_failed({ name });
		}
	}

	/** A view shows this chat again: what finished while nobody looked is not read aloud. */
	reopen(): void {
		this.watchKey = "";
	}

	// ─── composer ──────────────────────────────────────────────────────────

	/** The messages of the open crewmate that are not a task yet, oldest first. */
	get pending(): PendingSend[] {
		const sel = crew.selected;
		if (!sel) return [];
		const key = crewmateKey(sel.hostKey, sel.crewmateId);
		return this.outgoing.filter((p) => p.key === key);
	}

	/** A message of the open crewmate is on its way: the header says so. */
	get sending(): boolean {
		return this.pending.some((p) => p.state === "sending");
	}

	/**
	 * Send the words of the box with its pictures. The message is in the thread and the box is empty at once; hostd's
	 * answer settles the bubble. A rejection keeps the words in the box: a bare `/ui` is no task.
	 */
	send(text: string, pictures: Attachment[] = []): Promise<void> {
		this.follow();
		// `/ui` and `/readonly` in either order, as Telegram reads them.
		const first = splitUi(text);
		const second = splitReadOnly(first.prompt);
		const third = splitUi(second.prompt);
		const ui = first.ui || third.ui;
		const prompt = third.prompt;
		const readOnly = this.readOnly || second.readOnly;
		const usage =
			ui && !prompt
				? m.crew_chat_composer_ui_usage()
				: second.readOnly && !prompt
					? m.crew_chat_composer_read_only_usage()
					: undefined;
		if (usage) {
			toast.error(usage);
			return Promise.reject(new Error(usage));
		}
		const images = pictures.map(toImage);
		const sent = this.enqueue(prompt, images, ui, this.dictation.dictated, this.followUp?.id, readOnly);
		this.followUp = null;
		this.readOnly = false;
		this.dictation.draftChanged("");
		return sent;
	}

	/**
	 * Send words that are not the composer's draft (a first task picked from the new crewmate's card): the same bubble
	 * and delivery as `send`, and what is typed in the box stays there.
	 */
	sendNow(text: string): Promise<void> {
		this.follow();
		return this.enqueue(text, [], false, false);
	}

	/**
	 * The next message continues finished task `t`: the box says which (what is typed stays), and hostd starts the new task from
	 * that task's work and tells it the request and the reply. Sending, or the box's own ✕, ends it.
	 */
	startFollowUp(t: CrewmateTask): void {
		this.follow();
		this.followUp = followOf(t);
		this.focusComposer();
	}

	/** The words of a message that went back into the box keep what they continued, when that task is still in the thread. */
	private resumeFollowUp(id: string | undefined): void {
		const t = id ? crew.tasks.find((x) => x.id === id) : undefined;
		if (t) this.followUp = followOf(t);
	}

	/** Answers a crewmate's open question. A refused one is kept on the card (`failures`) and rejects. */
	async reply(askId: string, answer: { key: string } | { text: string }): Promise<void> {
		delete this.failures[askId];
		this.dictation.draftChanged("");
		try {
			await crew.crewmateAnswer(askId, answer);
		} catch (e) {
			this.failures[askId] = errText(e);
			throw e;
		}
		this.sentAnswers = {
			...this.sentAnswers,
			[askId]: "key" in answer ? { kind: "key", value: answer.key } : { kind: "text", value: answer.text },
		};
	}

	/** Put words and pictures back in the box of crewmate `key`, before what has been typed since. */
	private giveBack(key: string | null, words: string, images: PendingImage[] = []): void {
		if (key === null) return;
		const pictures = images.map(toAttachment);
		// Words that came back are somewhere to be seen: the box stays, also on a chat with nothing else in it.
		this.writingFor = key;
		if (key === this.draftKey && this.box) return this.box.prepend(words, pictures);
		const at = draftOf(key);
		const held = loadDraft(at);
		saveDraft(at, {
			text: words && held.text.trim() ? `${words}\n${held.text}` : words || held.text,
			images: [...pictures, ...held.images].slice(0, MAX_ATTACHMENTS),
		});
	}

	/**
	 * The open crewmate may have changed. Each has its own draft (the box keeps them); what goes with it here is the
	 * "dictated" mark and the task it follows up. Called when the selection changes, and as a send starts.
	 */
	follow(): void {
		const key = this.openKey();
		if (key === this.draftKey) return;
		const left = this.draftKey;
		this.draftKey = key;
		if (left === null) return;
		if (this.dictation.dictated) this.dictatedDrafts.add(left);
		else this.dictatedDrafts.delete(left);
		this.dictation.dictated = this.dictatedDrafts.has(key);
		// A task of the crewmate left is not one of the crewmate now open.
		this.followUp = null;
	}

	/** Put the message on the thread (as the person's bubble) and send it once the ones before it went. */
	private enqueue(
		prompt: string,
		images: PendingImage[],
		ui: boolean,
		dictated: boolean,
		followUpOf?: string,
		readOnly = false,
		route?: "after",
	): Promise<void> {
		const sel = crew.selected;
		if (!sel) return Promise.resolve();
		const id = crypto.randomUUID();
		const to = { hostKey: sel.hostKey, crewmateId: sel.crewmateId };
		this.outbox.set(id, { to, images, ui, dictated, followUpOf, readOnly, route });
		this.outgoing = [
			...this.outgoing,
			{
				id,
				key: crewmateKey(to.hostKey, to.crewmateId),
				prompt,
				images: images.map((i) => ({ name: i.name, mime: i.mime, bytes: i.bytes.length })),
				state: "sending",
			},
		];
		return this.deliver(id);
	}

	private deliver(id: string): Promise<void> {
		// One line per server: a message held for one that is being updated holds up no other.
		const key = this.outbox.get(id)?.to.hostKey ?? "";
		const run = (this.lines.get(key) ?? Promise.resolve()).then(() => this.post(id));
		this.lines.set(key, run);
		return run;
	}

	/** One send: the bubble is the task once hostd made it, or says why it did not go. Never throws. */
	private async post(id: string): Promise<void> {
		const out = this.outbox.get(id);
		const p = this.outgoing.find((x) => x.id === id);
		if (!out || !p) return;
		try {
			// A message of the chat is answered at once when the crewmate is busy.
			await crew.sendTask(
				p.prompt,
				out.images,
				out.ui,
				out.dictated,
				out.to,
				out.followUpOf,
				out.readOnly,
				out.route ?? "auto",
			);
			this.forget(id);
		} catch (e) {
			this.mark(id, { state: "failed", error: errText(e) });
		}
	}

	private mark(id: string, patch: Partial<PendingSend>): void {
		this.outgoing = this.outgoing.map((p) => (p.id === id ? { ...p, ...patch } : p));
	}

	private forget(id: string): void {
		this.outbox.delete(id);
		this.outgoing = this.outgoing.filter((p) => p.id !== id);
	}

	/** The bytes of a picture of a message on its way. */
	pendingImage(id: string, n: number): PendingImage | undefined {
		return this.outbox.get(id)?.images[n];
	}

	/** Send a message that did not go again: same words, same images, same command id (hostd acts once). */
	retryPending(id: string): Promise<void> {
		this.mark(id, { state: "sending", error: undefined });
		return this.deliver(id);
	}

	/**
	 * Take a message that did not go back into the box to change it. What is being typed now stays: the failed words
	 * go first. Its images and its "dictated" mark come back with it.
	 */
	edit(id: string): void {
		const p = this.outgoing.find((x) => x.id === id);
		const out = this.outbox.get(id);
		if (!p || !out) return;
		this.follow();
		this.giveBack(this.draftKey, marked(p.prompt, out.ui, out.readOnly), out.images);
		if (out.dictated) this.dictation.dictated = true;
		this.resumeFollowUp(out.followUpOf);
		this.forget(id);
		this.focusComposer();
	}

	/** The images the person sent with `t` (not the agent's captures), read back from the crew server. */
	private ownerImages(t: CrewmateTask): Promise<PendingImage[]> {
		const route = hostArgs();
		return Promise.all(
			(t.attachments ?? [])
				.filter((a) => a.source !== "agent")
				.map(async (a) => {
					const got = await cachedAttachment(
						`${route.host ?? ""}\n${crew.selected?.crewmateId}\n${t.id}\n${a.name}`,
						() => ({ id: crew.selected?.crewmateId ?? "", task: t.id, name: a.name, ...route }),
						(cmd, args) => hostCall(cmd, args),
					);
					return { name: a.name, mime: got.mime, bytes: got.bytes };
				}),
		);
	}

	/** A message the crewmate only answered is work after all: send the same words as a task. */
	doAfter(t: CrewmateTask): Promise<void> {
		this.follow();
		return this.enqueue(t.prompt, [], false, false, undefined, !!t.read_only, "after");
	}

	/** Send a task that failed or was cancelled again, with the images the person sent with it (not the agent's captures). */
	async retryTask(t: CrewmateTask): Promise<void> {
		this.follow();
		let images: PendingImage[];
		try {
			images = await this.ownerImages(t);
		} catch (e) {
			// Not sent without its images: the task above keeps its Retry.
			toast.error(errText(e));
			return;
		}
		return this.enqueue(t.prompt, images, !!t.ui, false, t.follow_up_of, !!t.read_only);
	}

	/**
	 * Send a read-only task again with changes allowed: the card's button after hostd refused it calls. A new task, with the
	 * images the person sent, never the old one upgraded.
	 */
	async runAgainWithChanges(t: CrewmateTask): Promise<void> {
		this.follow();
		let images: PendingImage[];
		try {
			images = await this.ownerImages(t);
		} catch (e) {
			toast.error(errText(e));
			return;
		}
		return this.enqueue(t.prompt, images, !!t.ui, false, t.follow_up_of, false);
	}

	/**
	 * Take a sent task's words (and the images it went with) back into the box to change them: what is being typed stays,
	 * the task's words go first. When its images cannot be read back the words still come, and the failure is said.
	 */
	async editTask(t: CrewmateTask): Promise<void> {
		this.follow();
		const key = this.draftKey;
		this.giveBack(key, marked(t.prompt, !!t.ui, !!t.read_only));
		this.resumeFollowUp(t.follow_up_of);
		this.focusComposer();
		try {
			this.giveBack(key, "", await this.ownerImages(t));
		} catch (e) {
			toast.error(errText(e));
		}
	}

	/**
	 * Stop the running task of the open crewmate (or `taskId`), with no question asked: the one Stop of the header, the
	 * box, Escape and the task's menu. It can be asked once; `isStopping` says it is under way.
	 */
	async stop(taskId?: string): Promise<void> {
		const sel = crew.selected;
		const id = taskId ?? crew.selectedCrewmate?.running_task?.id;
		if (!sel || !id || this.isStopping(id)) return;
		this.stopping = withKey(this.stopping, id, true);
		try {
			await crew.cancelTask(id);
			await crew.refreshHost(sel.hostKey);
		} catch (e) {
			this.stopping = withKey(this.stopping, id, false);
			toast.error(errText(e));
		}
	}

	/** A Stop was sent for the task and it has not ended yet. */
	isStopping(taskId: string | undefined): boolean {
		if (!taskId || !this.stopping.has(taskId)) return false;
		const state = crew.tasks.find((t) => t.id === taskId)?.state;
		return state !== "done" && state !== "failed" && state !== "cancelled";
	}

	/** The open crewmate's key (`crew.selected`), "" when none is open. */
	private openKey(): string {
		const sel = crew.selected;
		return sel ? crewmateKey(sel.hostKey, sel.crewmateId) : "";
	}

	/** The crewmate whose first-task card was answered with "Other…": its message box is on screen. */
	private writingFor = $state<string | null>(null);

	/**
	 * Whether the message box shows next to the first-task card: only once the person said they will type (`write`), or
	 * when something is already typed for this crewmate.
	 */
	get writing(): boolean {
		const key = this.openKey();
		if (this.writingFor === key) return true;
		const draft = loadDraft(draftOf(key));
		return draft.text.trim() !== "" || draft.images.length > 0;
	}

	/** "Other…" on the first-task card: the box comes, with the cursor in it. */
	async write(): Promise<void> {
		this.writingFor = this.openKey();
		await tick();
		this.focusComposer();
	}

	focusComposer(): void {
		this.box?.focus();
	}

	/** Pictures for the box from the picker or a paste: of the new ones, those that pass; each refusal is a toast. */
	async accept(files: File[], held: Attachment[]): Promise<Attachment[]> {
		const r = await addImages(held.map(toImage), files);
		for (const msg of r.errors) toast.error(msg);
		return r.images.slice(held.length).map(toAttachment);
	}

	// ─── approvals ─────────────────────────────────────────────────────────

	resetApprovals(): void {
		this.answeredReqs = {};
		this.failures = {};
		this.wholeInputs = {};
	}

	/** Answers a held call. A refused answer is kept on the card (`failures`) and rejects. */
	async approval(paneKey: string, req: string, answer: ApprovalAnswer): Promise<void> {
		delete this.failures[req];
		try {
			await crew.approve(paneKey, req, answer);
		} catch (e) {
			this.failures[req] = errText(e);
			throw e;
		}
		this.answeredReqs = { ...this.answeredReqs, [req]: { ...answer, at: Date.now() } };
	}

	/** Reads the whole input of a held call whose event left it out (`agent_approval_input`). */
	async readInput(paneKey: string, req: string): Promise<void> {
		this.wholeInputs[req] = {};
		try {
			this.wholeInputs[req] = { input: await crew.approvalInput(paneKey, req) };
		} catch {
			// The card says it could not be read, and offers another try.
			this.wholeInputs[req] = { failed: true };
		}
	}

	/** A microphone for a card of this chat: records, transcribes, and hands the transcript to `submit` (hostd decides). */
	voiceAnswer(
		kind: CardKind,
		submit: (transcript: string) => Promise<unknown>,
		onview: (v: VoiceVerdict, view: VerdictView) => void,
	): VoiceAnswer {
		return new VoiceAnswer(this.voiceDeps(), kind, submit, onview);
	}

	/** The transcript of an approval, as heard: hostd's rules decide (`agent_approve_voice`); the reply is its verdict. */
	approvalVoice(paneKey: string, req: string, transcript: string): Promise<unknown> {
		return crew.approveVoice(paneKey, req, transcript, voiceLang());
	}

	/** hostd decided an approval from a voice answer: the card leaves its one line, as for a tap. */
	approvedByVoice(req: string, allow: boolean): void {
		this.answeredReqs = { ...this.answeredReqs, [req]: { allow, scope: "once", at: Date.now() } };
	}

	// ─── replies: fold, full text ────────────────────────────

	setExpanded(key: string, on: boolean): void {
		this.expandedResults = withKey(this.expandedResults, key, on);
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
		delete this.cardDrafts[`choose:${taskId}`];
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
}
