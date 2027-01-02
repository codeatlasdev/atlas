<!--
	CrewChat — the crew chat on the shared chat (`lib/chat`): this crewmate's tasks as turns, its cards, its box. It
	loads when a chat opens, never at startup.
-->
<script lang="ts" module>
	import { readyEngines } from "#lib/crew/readyEngines.ts";

	/** The engines each server has ready, read once: asking runs a check per engine on the server. */
	const ready = new Map<string, Promise<string[]>>();
	const enginesOf = (hostKey: string) => {
		let held = ready.get(hostKey);
		if (!held) {
			held = readyEngines(hostKey);
			ready.set(hostKey, held);
			held.catch(() => ready.delete(hostKey));
		}
		return held;
	};
</script>

<script lang="ts">
	import { onDestroy, onMount, untrack } from "svelte";
	import { X } from "@lucide/svelte";
	import { Button, toast } from "@codeatlasdev/ui";
	import Chat from "#lib/chat/Chat.svelte";
	import type { ChildItem } from "#lib/chat/model.ts";
	import type { ThreadActions } from "#lib/chat/Thread.svelte";
	import type Transcript from "#lib/chat/Transcript.svelte";
	import type { PictureRef } from "#lib/chat/wire.ts";
	import { errText } from "#lib/api.ts";
	import type { Attachment } from "#lib/chat/draft.ts";
	import { hostCall } from "#lib/host.ts";
	import { COMMENT_MAX, makeAnswer } from "#lib/crew/permissionMode.ts";
	import { projectName } from "#lib/crew/projectRef.ts";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { cachedAttachment } from "#lib/crew/attachmentCache.ts";
	import { groupTasks } from "#lib/crew/crewLogic.ts";
	import { answersAtOnce, placeInLine, threadOrder } from "#lib/crew/side.ts";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { delegatedByLine, lookupOf } from "#lib/crew/delegation.ts";
	import { normalizeLook } from "#lib/crew/look.ts";
	import { sharedPeople } from "#lib/crew/people/people.svelte.ts";
	import { triggerIcon } from "#lib/crew/settings/triggerIcons.ts";
	import { voiceStatus } from "#lib/crew/voice/status.svelte.ts";
	import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { authorName, isShared } from "./authors.ts";
	import { draftOf, type ChatState } from "./chat.svelte.ts";
	import HeldExtra from "./HeldExtra.svelte";
	import HeldVoice from "./HeldVoice.svelte";
	import { heldCalls, waitingCards } from "./heldCalls.ts";
	import DictateButton from "./DictateButton.svelte";
	import {
		type EngineSetup,
		engineIdOf,
		engineLabel,
		engineSetupOf,
		setupBefore,
		setupCardFor,
	} from "./engineSetup.ts";
	import EngineSetupCard from "./EngineSetupCard.svelte";
	import { holdMic } from "./dictationKeys.ts";
	import DictationStatus from "./DictationStatus.svelte";
	import FirstTasks from "./FirstTasks.svelte";
	import ModePicker from "./ModePicker.svelte";
	import { crewPicker, pickerChange } from "./picker.ts";
	import { pictureUrls } from "./pictureUrls.ts";
	import { roomPresence } from "./presence.svelte.ts";
	import ReadAloudToggle from "./ReadAloudToggle.svelte";
	import ReadOnlyToggle from "./ReadOnlyToggle.svelte";
	import { expandKey, inputOmitted, needsDateSeparator, sourceLabel } from "./taskView.ts";
	import ThreadSkeleton from "./ThreadSkeleton.svelte";
	import TurnAfter from "./TurnAfter.svelte";
	import TurnBefore from "./TurnBefore.svelte";
	import { answeredText, createTurns } from "./turns.ts";
	import { isPicture, MAX_BYTES } from "#lib/crew/attachments.ts";
	import { fileAt } from "#lib/chat/reach.ts";
	import { takesKeys } from "#lib/chat/takesKeys.ts";
	import "./chat.css";

	let {
		tasks: given,
		loading,
		crewmate,
		hostKey,
		chat,
		unreadIdx,
		online,
		blocked,
		placeholder,
	}: {
		/** Tasks oldest first. */
		tasks: CrewmateTask[];
		loading: boolean;
		crewmate: Crewmate;
		hostKey: string;
		chat: ChatState;
		/** Index of the first task newer than the last time the person looked, or -1. */
		unreadIdx: number;
		online: boolean;
		/** Nothing can be sent: `placeholder` says why. */
		blocked: boolean;
		placeholder: string;
	} = $props();

	const tasks = $derived(threadOrder(given));
	const updating = $derived(updatingServer(hostKey));
	const hint = $derived(
		crew.servers.find((s) => s.key === hostKey)?.sideCap && answersAtOnce(engineIdOf(crewmate))
			? m.crew_side_hint({ name: crewmate.name })
			: undefined,
	);
	const people = $derived(sharedPeople(hostKey)?.people ?? null);
	const shared = $derived(isShared(people));
	/** On a server with several people a message on its way is yours: the thread names it, as it will once it is a task. */
	const me = $derived(
		people && shared
			? authorName(
					{ kind: "member", id: people.me, name: people.members.find((x) => x.id === people.me)?.name ?? "" },
					people,
				)
			: undefined,
	);
	const lookup = $derived(
		lookupOf(crew.boardEntries, crew.servers.find((s) => s.key === hostKey)?.crewmates ?? []),
	);
	const byId = $derived(new Map(tasks.map((t) => [t.id, t])));
	const grouped = $derived(groupTasks(tasks));
	const days = $derived(
		new Set(tasks.filter((_, i) => needsDateSeparator(tasks, !!grouped[i]?.groupStart, i)).map((t) => t.id)),
	);
	const unreadId = $derived(given[unreadIdx]?.id);
	const fromOf = (t: CrewmateTask) => delegatedByLine(t, lookup) ?? sourceLabel(t.source);
	const answeredOf = (req: string) => chat.answeredReqs[req] ?? crew.settledBy[req];
	const heldOf = (id: string) =>
		crewmate.pending_approval?.pane_key === `crew:${crewmate.id}:${id}`
			? crewmate.pending_approval
			: undefined;

	const engine = $derived(engineLabel(engineIdOf(crewmate)));

	const turnsOf = createTurns();
	const turns = $derived(
		turnsOf(
			tasks,
			crew.runs,
			chat.pending.map((p) => ({
				id: p.id,
				prompt: p.prompt,
				state: p.state,
				error:
					p.state === "sending" && updating ? m.crew_chat_waits_for_update({ server: updating }) : p.error,
				pictures: p.images
					.map((image, n) => ({ ...image, hash: `${p.id}/${n}`, origin: "person" }))
					.filter((image) => isPicture(image.mime)),
				files: p.images.filter((image) => !isPicture(image.mime)).map((image) => image.name),
			})),
			(t) => ({
				// A person outside the crew is always named, on a server with one person too (#1317).
				author:
					t.author && (shared || t.author.kind === "end_user") ? authorName(t.author, people) : undefined,
				held: heldOf(t.id),
				answered: answeredOf,
				stopping: chat.isStopping(t.id),
				place: placeInLine(t, given),
				sentAnswer: t.ask ? chat.sentAnswers[t.ask.id] : undefined,
				full: chat.expandedResults.has(expandKey.full(t.id)),
				updating: updating ?? undefined,
				engine,
				// Read from the store: the same list the card under the turn reads.
				setup: t.state === "failed" && !!setupCardFor(t, crew.tasks),
				before: !!(days.has(t.id) || t.id === unreadId || t.trigger_event || t.read_only || fromOf(t)),
			}),
			me,
		),
	);

	/** A task that ran before this desktop opened reads its events when its turn is first drawn. */
	const seen = (id: string) => () => crew.ensureRun(crewmate.id, id);

	// ─── pictures ───
	const urls = pictureUrls();
	onDestroy(urls.clear);
	const loadPicture = async (picture: PictureRef, size: "thumb" | "full") =>
		urls.of(...locate(picture, size));
	const readPicture = async (picture: PictureRef) => urls.blob(...locate(picture, "full"));
	/** Where a picture's bytes are: its key among the held ones, and how to read them. */
	function locate(
		picture: PictureRef,
		size: "thumb" | "full",
	): [string, () => Promise<{ bytes: Uint8Array; mime: string }>] {
		const [owner, n] = picture.hash.split("/");
		const waiting = chat.pendingImage(owner!, Number(n));
		if (waiting) return [picture.hash, async () => waiting];
		const name = picture.name ?? "";
		// The person's pictures are keyed by their task; the agent's by the bytes' hash, in an attachment or an event.
		const task =
			byId.get(owner!) ??
			tasks.find(
				(t) =>
					t.attachments?.some((a) => a.sha256 === picture.hash) ||
					crew.runs.get(t.id)?.items.some((i) => i.kind === "picture" && i.picture.hash === picture.hash),
			);
		if (!task) throw new Error("unknown picture");
		const read = (file: string) =>
			cachedAttachment(
				`${hostKey}\n${crewmate.id}\n${task.id}\n${file}`,
				() => ({ id: crewmate.id, task: task.id, name: file, ...(hostKey ? { host: hostKey } : {}) }),
				(cmd, args) => hostCall(cmd, args),
			);
		// An engine's picture is named by its hash and has a thumbnail beside it; an attachment has only the file.
		const thumb = size === "thumb" && name === picture.hash;
		return [
			`${task.id}/${name}/${thumb}`,
			() => (thumb ? read(`${name}.thumb`).catch(() => read(name)) : read(name)),
		];
	}

	// ─── the box ───
	let transcript = $state<ReturnType<typeof Transcript>>();
	const dictation = $derived(chat.dictation);
	const unsupported = $derived(!!voiceStatus.loaded[hostKey] && !voiceStatus.of(hostKey));
	const mic = holdMic(
		untrack(() => chat.dictation),
		{
			read: () => chat.box?.read() ?? { value: "", start: 0, end: 0 },
			write: (value, cursor) => void chat.box?.write(value, cursor),
		},
		() => unsupported,
	);
	onMount(() => {
		void chat.dictation.attach();
		// Unmounting releases the microphone and drops what was recorded. The chat state outlives this view: words that
		// come back later must go to the draft, not into a box that is gone.
		return () => {
			chat.dictation.dispose();
			chat.box = undefined;
		};
	});

	const working = $derived(crewmate.state === "working" || crewmate.state === "needs_you");
	// ─── what waits for the person ───
	const held = $derived(heldCalls(crewmate, tasks, crew.runs));
	const asks = $derived(
		waitingCards(crewmate, tasks, held, {
			noApprove: crew.scopeReason(hostKey, "approve"),
			noAct: crew.scopeReason(hostKey, "act"),
			answered: (id) => !!answeredOf(id) || !!chat.sentAnswers[id],
			failures: chat.failures,
			wholeInputs: chat.wholeInputs,
		}),
	);
	$effect(() => {
		for (const pa of held)
			if (inputOmitted(pa.tool_input_omitted) && !untrack(() => chat.wholeInputs[pa.req]))
				untrack(() => void chat.readInput(pa.pane_key, pa.req));
	});
	const callOf = (req: string) => held.find((pa) => pa.req === req)!;

	/** An answer to a held call, bound to the call as it was shown. */
	function answerCall(req: string, allow: boolean, scope: "once" | "task", comment = "") {
		const pa = callOf(req);
		const digest = chat.wholeInputs[req]?.input === undefined ? undefined : pa.tool_input_omitted?.sha256;
		return chat.approval(pa.pane_key, req, makeAnswer(allow, scope, comment, pa.action_hash, digest));
	}
	const decisions = {
		get asks() {
			return asks;
		},
		cwd: "",
		get engine() {
			return engine ?? "";
		},
		get place() {
			const p = crewmate.project;
			return [projectName(p), p?.branch].filter(Boolean).join(" · ");
		},
		whenReadOnly: true,
		// A refusal is said on the card, which stays.
		allow: (req: string, always: boolean) => answerCall(req, true, always ? "task" : "once").catch(() => {}),
		async deny(req: string, reason: string, images: Attachment[]) {
			// Words hostd would cut, and pictures, follow the no as the next message.
			const inside = !images.length && reason.trim().length <= COMMENT_MAX;
			await answerCall(req, false, "once", inside ? reason : "");
			if (!inside) await chat.send(reason, images);
		},
		reply(id: string, answers: Record<string, string[]>) {
			const value = answers[id]?.[0] ?? "";
			const key = tasks.find((t) => t.ask?.id === id)?.ask?.options.find((o) => o.title === value)?.key;
			return chat.reply(id, key === undefined ? { text: value } : { key });
		},
		get extra() {
			return heldExtra;
		},
		get trailing() {
			return crew.scopeReason(hostKey, "approve") === null ? heldVoice : undefined;
		},
	};

	// ─── an engine that cannot start a task ───
	/** Asked when the chat opens and again when its newest task moves. A task that failed for it has the card itself. */
	const question = $derived.by(() => {
		const newest = tasks.reduce<CrewmateTask | undefined>((a, b) => (a && a.ts > b.ts ? a : b), undefined);
		if (!online || blocked || newest?.state === "running" || (newest && engineSetupOf(newest)))
			return undefined;
		return [hostKey, crewmate.id, engineIdOf(crewmate), newest?.id, newest?.state].join("\n");
	});
	let found = $state<{ of: string; kind?: EngineSetup | undefined }>();
	const mate = $derived([hostKey, crewmate.id, engineIdOf(crewmate)].join("\n"));
	const lacks = $derived(question !== undefined && found?.of === mate ? found.kind : undefined);
	$effect(() => {
		if (question === undefined) return;
		let live = true;
		const of = untrack(() => mate);
		untrack(() => setupBefore(hostKey, crewmate)).then(
			(kind) => live && (found = { of, kind }),
			// Not known: the task says it if it is so.
			() => {},
		);
		return () => (live = false);
	});

	// ─── engine and effort ───
	let engines = $state<string[]>([]);
	$effect(() => {
		const key = hostKey;
		engines = [];
		if (!online) return;
		let live = true;
		enginesOf(key)
			.then((r) => live && (engines = r))
			// Unreachable: the picker offers the engine it has.
			.catch(() => {});
		return () => (live = false);
	});
	const choice = $derived(crew.ownerOnlyReason(hostKey) === null ? crewPicker(crewmate, engines) : undefined);
	const models = $derived(
		choice && {
			...choice,
			onselect: (next: Parameters<typeof pickerChange>[1]) => {
				const patch = pickerChange(crewmate, next);
				if (patch)
					void crew
						.updateCrewmate(hostKey, crewmate.id, patch as Parameters<typeof crew.updateCrewmate>[2])
						.catch((e) => toast.error(errText(e)));
			},
		},
	);

	// ─── actions ───
	const actions: ThreadActions = {
		retry: (id) => void chat.retryPending(id),
		edit: (id) => chat.edit(id),
		// A delegated task has a run of its own, in its crewmate's chat.
		openChild: (child: ChildItem) => {
			if (!child.task) return;
			void crew.select(hostKey, child.task.crewmate);
			crew.focusTask = child.task.task;
		},
	};

	// Opened from a Board card: bring that task into view once it is in the thread.
	$effect(() => {
		const id = crew.focusTask;
		if (!id || !transcript) return;
		if (turns.some((t) => t.input.id === id)) {
			untrack(() => transcript!.reveal(`${id}:`));
			crew.focusTask = null;
		} else if (!loading && turns.length) crew.focusTask = null;
	});

	// Opening a crewmate is opening its box.
	$effect(() => (void crewmate.id, chat.box ? takesKeys(chat.box) : undefined));

	const firstTasks = $derived(turns.length === 0 && !loading && !crew.tasksError);
	const context = $derived(turns.findLast((t) => t.turn?.context)?.turn?.context);
</script>

<!-- The read of the conversation failed: said in place, never the empty "first meeting" of a crewmate with history. -->
{#if crew.tasksError}
	<div class="load-failed" role="alert">
		<span>{m.crew_conv_load_failed({ reason: crew.tasksError })}</span>
		<Button size="sm" variant="outlined" {loading} onclick={() => void crew.retryTasks()}>
			{m.common_action_retry()}
		</Button>
	</div>
{/if}

<Chat
	bind:transcript
	bind:box={chat.box}
	{turns}
	options={{ offline: !online }}
	accent={normalizeLook(crewmate.look, crewmate.id).color}
	{actions}
	snippets={{ turnBefore, turnAfter }}
	{decisions}
	answeredBy={(_, req) => answeredText(answeredOf(req))}
	{loadPicture}
	{readPicture}
	empty={turns.length ? undefined : loading ? skeleton : firstTasks ? first : undefined}
	composer={{
		draftKey: draftOf(crewmateKey(hostKey, crewmate.id)),
		name: crewmate.name,
		// Why nothing can be sent is said once, above the box; a docked card says its own wait.
		placeholder: blocked || asks.some((a) => !a.locked && !a.options_only) ? undefined : placeholder,
		working,
		busy: hint,
		blocked: blocked ? { title: placeholder, readOnly: true } : undefined,
		context,
		models,
		pills,
		above,
		accept: (files, held) => chat.accept(files, held),
		...(chat.takesFiles
			? { carries: (path: string) => fileAt(path, MAX_BYTES) }
			: { nolinks: m.chat_file_only_pictures() }),
		onkey: (e) => mic.keys(e),
		ondraft: (draft) => {
			untrack(() => chat.dictation.draftChanged(draft.text));
			if (draft.text.trim()) roomPresence.typing();
			else roomPresence.stoppedTyping();
		},
		onsend: (text, images) => chat.send(text, images),
		onstop: crewmate.running_task ? () => void chat.stop() : undefined,
	}}
/>

<div class="sr" role="status" aria-live="polite">{chat.announcement}</div>

{#snippet skeleton()}
	<div class="fill"><ThreadSkeleton /></div>
{/snippet}

{#snippet first()}
	<div class="fill"><FirstTasks {crewmate} {chat} /></div>
{/snippet}

{#snippet turnBefore(id: string)}
	{@const t = byId.get(id)}
	{#if t}
		<div {@attach seen(id)}>
			<TurnBefore
				task={t}
				day={days.has(id)}
				unread={id === unreadId}
				from={fromOf(t)}
				triggerIcon={t.trigger_event ? triggerIcon(t.trigger_event.kind) : undefined}
			/>
		</div>
	{/if}
{/snippet}

{#snippet turnAfter(id: string)}
	{@const t = byId.get(id)}
	{#if t}
		<div {@attach seen(id)} data-task-id={id}>
			<TurnAfter
				task={t}
				{crewmate}
				{hostKey}
				{chat}
				docked={t.action?.kind === "approval" && asks.some((a) => a.id === (t.action as { req: string }).req)}
			/>
		</div>
	{/if}
{/snippet}

{#snippet heldExtra(req: string)}
	{@const pa = held.find((x) => x.req === req)}
	{#if pa}
		<HeldExtra approval={pa} {chat} />
	{/if}
{/snippet}

{#snippet heldVoice(req: string)}
	{@const pa = held.find((x) => x.req === req)}
	{#if pa}<HeldVoice approval={pa} {chat} {hostKey} />{/if}
{/snippet}

{#snippet above()}
	{#if lacks}
		<div class="lacks" role="status">
			<EngineSetupCard before={lacks} {crewmate} {hostKey} {chat} onready={() => (found = undefined)} />
		</div>
	{/if}
	{#if chat.followUp}
		<div class="following" data-following>
			<span>{m.crew_chat_composer_following_up({ task: chat.followUp.label })}</span>
			<button
				type="button"
				aria-label={m.crew_chat_composer_stop_following_up()}
				title={m.crew_chat_composer_stop_following_up()}
				onclick={() => (chat.followUp = null)}><X size={12} /></button
			>
		</div>
	{/if}
	<DictationStatus {dictation} />
	{#if chat.speech.error}<span class="held" role="alert">{chat.speech.error}</span>{/if}
{/snippet}

{#snippet pills()}
	<span class="pills">
		<ModePicker {crewmate} {hostKey} /><ReadOnlyToggle {chat} />
		<ReadAloudToggle {chat} />
		<DictateButton {dictation} {mic} {unsupported} disabled={blocked} />
	</span>
{/snippet}

<style>
	.fill {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 20px clamp(24px, 5%, 64px) 8px;
	}
	.load-failed {
		display: flex;
		align-items: center;
		justify-content: center;
		flex-wrap: wrap;
		gap: 10px;
		margin: 12px 20px 0;
		padding: 10px 12px;
		border-radius: 10px;
		background: color-mix(in oklab, var(--ca-semantic-error) 10%, transparent);
		font-size: 12.5px;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
	.held {
		font-size: 12px;
		color: color-mix(in oklab, var(--ca-semantic-warning) 80%, var(--ca-text-primary));
	}
	.lacks {
		min-width: 0;
		padding: 2px 6px 6px;
	}
	.following {
		display: flex;
		align-items: center;
		gap: 6px;
		min-width: 0;
		padding: 0 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.following span {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.following button {
		display: grid;
		place-items: center;
		width: 20px;
		height: 20px;
		padding: 0;
		border: 0;
		border-radius: 50%;
		background: none;
		color: inherit;
		cursor: default;
	}
	/* Each control is an item of the message box's own bar: they share its line, and wrap one by one when it is narrow. */
	.pills {
		display: contents;
	}
	.pills :global(:is(.chip, .ca-chip)) {
		box-sizing: border-box;
		height: 24px;
		font-size: 12px;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
</style>
