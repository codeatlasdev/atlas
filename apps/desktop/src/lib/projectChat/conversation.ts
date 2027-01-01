/**
 * Owns: one project conversation as the app holds it, fed by hostd's `chat_*` commands and `chat_run` / `chat_text` /
 * `chat_peek` pushes. Opening reads hostd's record only; nothing is polled and nothing is sent twice. Plain TypeScript:
 * `onchange` tells the view, and `call` is the host, so tests drive it with recorded wire shapes.
 */
import { HelperWords } from "./helperWords.ts";
import { applyPeek } from "#lib/chat/model.ts";
import type { TurnData } from "#lib/chat/rows.ts";
import type { Attachment } from "#lib/chat/draft.ts";
import type { Queued } from "#lib/chat/queue.ts";
import type { TurnInput } from "#lib/chat/view.ts";
import { parsePeek } from "#lib/chat/wire.ts";
import { placed, type Aside } from "./aside.ts";
import { keepCopy, readCopy } from "./cache.ts";
import type { Menu } from "./chatMenu.svelte.ts";
import {
	Outbox,
	toAttachment,
	toImage,
	type Call,
	type Store,
	type Unsent,
	type WireImage,
	type WireMessage,
} from "./outbox.ts";
import {
	ConversationThread,
	listed,
	questionsOf,
	settled,
	type Ask,
	type Capabilities,
	type Options,
	type Raw,
	type Words,
} from "./thread.ts";

interface View {
	conversation: string;
	agent: string;
	cwd: string;
	session_id?: string | null;
	running: boolean;
	released: boolean;
	capabilities: Capabilities;
	options: Options;
	queue: { items: WireMessage[]; paused: boolean; steering?: string[] };
	draft: WireMessage | null;
	asks: Ask[];
	/** An older hostd has none. */
	asides?: Aside[];
	profile?: Profile;
	/** `chat:<conversation>` of the one that started it. */
	parent?: string;
}

/** The name, look and instructions the person gave this agent, whatever engine it runs. */
export interface Profile {
	name?: string;
	look?: unknown;
	instructions?: string;
}

/** A running turn this quiet is read again from the record: a push hostd could not queue is never sent twice. */
export const QUIET_MS = 15_000;

/** Run `f` once after `ms`; the result withdraws it. */
const after = (ms: number, f: () => void) => {
	const t = setTimeout(f, ms);
	return () => clearTimeout(t);
};

export class Conversation extends ConversationThread {
	sessionId: string | undefined;
	capabilities: Capabilities = {};
	released = false;
	/** hostd's record was read once: what changes from here on happened now. */
	synced = false;
	offline = false;
	/** What hostd refused last, in the app's words. */
	error: string | undefined;
	draft: WireMessage | null = null;
	profile: Profile = {};
	/** The conversation that started this one as its helper. */
	parent: string | undefined;
	/** The questions asked beside the turn. */
	asides: Aside[] = [];
	turns: TurnData[] = [];

	readonly helpers: HelperWords;
	#outbox: Outbox;
	#syncing: Raw[] | undefined;
	/** Said into the running turn, and not in hostd's hands yet. */
	#steering = new Map<string, string>();
	/** What the folder has to be trusted for, while a message waits on it. */
	#trust: { digest: string; dir: string; card: NonNullable<TurnInput["trust"]> } | undefined;
	#trusting = false;
	/** The messages whose text was read again. */
	#rereadOf = new Set<string>();
	/** The last message on its way: they reach hostd one at a time, in the order they were said. */
	#line: Promise<unknown> = Promise.resolve();
	/** Where the queued message that is being rewritten was: what is sent next takes its place. */
	#place: number | undefined;
	/** Moves with every draft and send: a slow draft never lands after a newer one. */
	#draftTurn = 0;
	/** Withdraws the pending look at the record. */
	#unwatch: (() => void) | undefined;

	constructor(
		readonly id: string,
		private call: Call,
		words: Words,
		private onchange: () => void = () => {},
		private store: Store = localStorage,
		pause: (ms: number) => Promise<unknown> = (ms) => new Promise((done) => setTimeout(done, ms)),
		private later = after,
	) {
		super(words);
		this.#outbox = new Outbox(id, call, store, pause);
		this.helpers = new HelperWords(this, this.#outbox, (e) => words.offline(e));
	}

	protected taken(id: string) {
		this.#steering.delete(id);
		this.#outbox.remove(id);
	}

	/** Every message the agent has not read, in the order it will: from the key press on, none is out of sight. */
	get waiting(): Queued[] {
		const mine = (id: string) => this.queue.some((q) => q.id === id);
		const steering = [...this.#steering].filter(([id]) => !mine(id));
		const sending = [...this.#outbox.unsent].filter(
			([id, u]) => u.hidden && !this.inputs.has(id) && !mine(id),
		);
		return [
			...this.queue.filter((q) => q.going),
			...steering.map(([id, text]) => ({ id, text, going: "turn" as const })),
			...this.queue.filter((q) => !q.going),
			...sending.map(([id, u]) => ({
				id,
				text: u.message.text,
				going: "host" as const,
			})),
		];
	}

	protected lost(message: string, after: number) {
		void this.#reread(message, after);
	}

	/**
	 * Read the record: the first time, after a reconnect, or when a line was missed. `take`: also take the session back
	 * from a terminal that is gone.
	 */
	async open(take = false): Promise<void> {
		if (this.#syncing) return;
		// The kept copy is on screen while hostd is asked: a frozen one takes long to be given up on.
		if (!this.agent) {
			this.#restore();
			this.#publish();
		}
		let read = false;
		this.#syncing = [];
		try {
			// Just updated: hostd answers once the old one has let go.
			const view = await this.#outbox.ask<View>("chat_open", {
				conversation: this.id,
				peek: !take,
			});
			this.offline = false;
			this.error = undefined;
			this.#view(view);
			// Only the queue as it is now: an older line of the record says nothing about a removal since.
			for (const m of view.queue.items) this.#outbox.queued(m.client_id);
			await this.#since();
			read = this.synced = true;
		} catch (e) {
			this.#failed(e);
		} finally {
			const held = this.#syncing ?? [];
			this.#syncing = undefined;
			for (const raw of held) this.push(raw);
			this.#publish();
			if (read) this.#remember();
		}
	}

	#view(v: View) {
		this.agent = v.agent;
		this.cwd = v.cwd;
		this.sessionId = v.session_id ?? undefined;
		this.capabilities = v.capabilities;
		this.options = listed(v.options);
		this.released = v.released;
		this.draft = v.draft;
		this.asides = v.asides ?? [];
		this.profile = v.profile ?? {};
		this.parent = v.parent?.startsWith("chat:") ? v.parent.slice(5) : undefined;
		this.applyQueue(v.queue);
		this.asks.clear();
		for (const ask of v.asks) this.asks.set(ask.id, ask);
	}

	/** Everything after the cursor, from the record. */
	async #since() {
		const r = await this.call<{ gen: number; events: Raw[] }>("chat_since", {
			conversation: this.id,
			gen: this.cursor.gen,
			seq: this.cursor.seq,
		});
		if (r.gen !== this.cursor.gen) this.reset(r.gen);
		for (const raw of r.events) this.apply(raw);
	}

	/** A live piece of text was lost: hostd still holds the pieces of a message that has not settled. */
	async #reread(message: string, after: number) {
		if (this.#rereadOf.has(message)) return;
		this.#rereadOf.add(message);
		try {
			const r = await this.call<{ gen: number; events: Raw[] }>("chat_since", {
				conversation: this.id,
				gen: this.cursor.gen,
				seq: after,
			});
			if (r.gen !== this.cursor.gen) return void this.open();
			for (const raw of r.events) this.apply(raw);
			this.#publish();
		} catch {
			// The settled message says it whole.
		}
	}

	/** One push of hostd. */
	push(raw: unknown): void {
		const o = raw as Raw;
		if (o?.conversation !== this.id) return;
		if (this.#syncing) return void this.#syncing.push(o);
		if (o.ev === "chat_aside") {
			this.asides = placed(this.asides, o.aside as Aside);
			return this.onchange();
		}
		if (o.ev === "chat_peek") {
			const peek = parsePeek(o);
			if (peek) this.thread = applyPeek(this.thread, peek);
		} else if (
			// A line is missing, or hostd numbers anew: the record says which.
			o.ev === "chat_run" &&
			(o.gen !== this.cursor.gen || (o.seq as number) > this.cursor.seq + 1)
		) {
			return void this.open();
		} else this.apply(o);
		this.#publish();
		// A turn that ended is what the offline copy is worth writing for.
		const event = o.event as Raw | undefined;
		if (event?.type === "phase" && settled(event.phase)) this.#remember();
	}

	/** While a turn runs, every change puts off the look at the record; a chat at rest wakes nothing. */
	#watch() {
		this.#unwatch?.();
		this.#unwatch = this.running === undefined ? undefined : this.later(QUIET_MS, () => void this.#catchUp());
	}

	/** The engine may be working with its lines not reaching this window: take what the record has. */
	async #catchUp() {
		if (this.#syncing) return;
		this.#syncing = [];
		try {
			await this.#since();
			this.offline = false;
		} catch (e) {
			this.#failed(e);
		} finally {
			const held = this.#syncing;
			this.#syncing = undefined;
			for (const raw of held) this.push(raw);
			this.#publish();
		}
	}

	#publish() {
		this.#watch();
		this.turns = this.rows();
		const card = this.#trust?.card;
		for (const [id, held] of this.#outbox.unsent)
			if (!this.inputs.has(id)) {
				if (!held.hidden)
					this.turns.push({
						input: this.#outbox.bubble(id, held, card),
						turn: undefined,
					});
			} else if (held.waiting && card) {
				// A Retry refused for trust: the card stands on the turn that is already there.
				const at = this.turns.findIndex((t) => t.input.id === id);
				this.turns[at] = {
					...this.turns[at]!,
					input: { ...this.turns[at]!.input, trust: card },
				};
			}
		// One card says it: the newest message that waits carries it.
		const lowest = this.turns.findLastIndex((t) => t.input.trust);
		for (let i = 0; i < lowest; i++)
			if (this.turns[i]!.input.trust)
				this.turns[i] = {
					...this.turns[i]!,
					input: { ...this.turns[i]!.input, trustBelow: true },
				};
		this.onchange();
	}

	#failed(e: unknown) {
		if (this.words.offline(e)) this.offline = true;
		this.error = this.words.error(e);
	}

	/** A command whose refusal is shown, not thrown. */
	async #do<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T | undefined> {
		try {
			const r = await this.call<T>(cmd, { conversation: this.id, ...args });
			this.error = undefined;
			return r;
		} catch (e) {
			this.#failed(e);
		} finally {
			this.#publish();
		}
	}

	/** Send, or queue while a turn runs. `clientId`: the same message again, which hostd takes once. */
	async send(text: string, images: Attachment[] = [], clientId = crypto.randomUUID()): Promise<void> {
		const place = this.#place;
		this.#place = undefined;
		await this.#send({ client_id: clientId, text, images: images.map(toImage) }, place);
	}

	/** `false`: the folder has to be trusted first. */
	async #send(message: WireMessage, place?: number): Promise<boolean> {
		const id = message.client_id;
		const busy = this.running !== undefined || this.queue.length > 0;
		this.#draftTurn++;
		const held: Unsent = {
			message,
			at: this.#outbox.unsent.get(id)?.at ?? Date.now(),
			state: "sending",
			...(busy && !this.#outbox.unsent.has(id) ? { hidden: true } : {}),
			...(place === undefined ? {} : { place }),
		};
		this.#outbox.add(id, held);
		this.#publish();
		const turn = this.#line.then(() => this.#deliver(held, busy));
		this.#line = turn.catch(() => {});
		return turn;
	}

	async #deliver(held: Unsent, busy: boolean): Promise<boolean> {
		const { message } = held;
		const id = message.client_id;
		try {
			await this.#outbox.unshelve(message);
			if (this.released) await this.call("chat_open", { conversation: this.id });
			this.released = false;
			const r = await this.#outbox.withPictures<{
				state: string;
				queued?: boolean;
			}>("chat_send", { client_id: id, text: message.text }, message.images);
			this.error = undefined;
			this.#outbox.uploaded(message.images);
			const { place } = held;
			if (r.queued && place !== undefined && place < this.queue.filter((q) => q.id !== id).length)
				await this.#do("chat_queue", { op: { do: "move", client_id: id, to: place } });
			// Its line may have arrived first; then hostd's copy is the one on screen.
			if (this.#outbox.unsent.get(id) !== held) {
				if (this.inputs.get(id)?.sent?.state === "sending") this.said(id, r.state);
			} else if (r.queued || r.state !== "accepted") {
				// The queue's card (or the line to come) says it; hostd has the words.
				if (!r.queued && this.inputs.has(id)) this.said(id, r.state);
				this.#outbox.remove(id);
			} else {
				held.state = "taken";
				if (busy) held.hidden = true;
			}
			this.#outbox.keep();
		} catch (e) {
			const code = (e as { code?: string }).code;
			const args = (e as { args?: Raw }).args ?? {};
			// Its line arrived before the failure: hostd has it.
			if (this.#outbox.unsent.get(id) !== held) {
				this.#failed(e);
				this.#publish();
				return true;
			}
			delete held.hidden;
			if (code === "chat.folder_not_trusted") {
				const runs = (args.runs ?? []) as NonNullable<TurnInput["trust"]>["runs"];
				this.#trust = {
					digest: String(args.digest ?? ""),
					dir: String(args.folder ?? this.cwd),
					card: {
						folder: String(args.root ?? this.cwd),
						runs,
						changed: runs.some((r) => r.new) && runs.some((r) => !r.new),
					},
				};
				held.state = "failed";
				held.error = this.words.trustFirst();
				held.waiting = true;
				this.#outbox.keep();
				this.#publish();
				return false;
			}
			this.#failed(e);
			// It may or may not have arrived when the host went quiet: the same id settles it.
			held.state = this.words.offline(e) ? "unknown" : "failed";
			held.error = this.words.error(e);
			this.#outbox.keep();
		}
		this.#publish();
		return true;
	}

	/** Trust the folder and send what waited, in order, or take the messages back. */
	async trust(yes: boolean): Promise<{ text: string; images: Attachment[] } | undefined> {
		const waiting = [...this.#outbox.unsent.values()].filter((u) => u.waiting);
		const trust = this.#trust;
		if (!trust || !waiting.length || this.#trusting) return;
		if (!yes) {
			for (const u of waiting) this.#outbox.remove(u.message.client_id);
			this.#trust = undefined;
			this.#publish();
			// A message the thread already shows stays there, with its Retry: the box gets no second copy.
			const back = waiting.filter((u) => !this.inputs.has(u.message.client_id));
			return {
				text: back.map((u) => u.message.text).join("\n"),
				images: back.flatMap((u) => u.message.images ?? []).map(toAttachment),
			};
		}
		this.#trusting = true;
		try {
			try {
				await this.#outbox.ask("chat_trust", {
					dir: trust.dir,
					agent: this.agent,
					digest: trust.digest,
				});
			} catch (e) {
				// What it would run changed since it was shown: the first send shows the new list.
				if ((e as { code?: string }).code !== "chat.folder_not_trusted") {
					this.#failed(e);
					this.#publish();
					return;
				}
			}
			for (const u of waiting) if (!(await this.#send(u.message))) break;
		} finally {
			this.#trusting = false;
		}
	}

	/**
	 * The person's "Retry". A message that never reached the engine keeps its id, so it is never taken twice; one hostd
	 * cannot confirm is sent as a new one, because the person asked for exactly that.
	 */
	async retry(turn: string): Promise<void> {
		const sent = this.inputs.get(turn)?.sent;
		let message =
			this.#outbox.unsent.get(turn)?.message ??
			(sent && {
				client_id: turn,
				text: sent.text,
				images: (sent.images ?? []).map((p) => ({
					mime: p.mime,
					hash: p.hash!,
				})),
			});
		if (!message) return;
		if (this.unconfirmed.has(turn)) message = { ...message, client_id: crypto.randomUUID() };
		await this.#send(message);
	}

	/**
	 * The message of a turn that failed, with what was said while it ran, again as a new one: hostd takes an id only
	 * once.
	 */
	async again(turn: string): Promise<void> {
		const first = this.inputs.get(turn)?.sent;
		if (!first) return;
		const later = this.thread.turns.find((t) => t.id === turn)?.items.filter((i) => i.kind === "said") ?? [];
		const all = [first, ...later];
		const sent = {
			text: all.map((s) => s.text).join("\n\n"),
			images: all.flatMap((s) => s.images ?? []),
		};
		const images = await this.attachments(sent.images.map((p) => ({ mime: p.mime, hash: p.hash! }))).catch(
			(e) => void this.#failed(e),
		);
		if (!images) return this.#publish();
		await this.send(sent.text, images);
	}

	/**
	 * A message that did not go, back to be changed. One that never reached hostd leaves the thread for the box; one the
	 * thread already has stays there as it was.
	 */
	async takeBack(turn: string): Promise<{ text: string; images: Attachment[] } | undefined> {
		const held = this.#outbox.unsent.get(turn)?.message;
		const sent = this.inputs.get(turn)?.sent;
		if (!held && !sent) return;
		try {
			if (held) await this.#outbox.unshelve(held);
			const images = held
				? (held.images ?? [])
				: (sent!.images ?? []).map((p) => ({ mime: p.mime, hash: p.hash! }));
			const back = { text: (held ?? sent!).text, images: await this.attachments(images) };
			this.#outbox.remove(turn);
			this.error = undefined;
			return back;
		} catch (e) {
			this.#failed(e);
		} finally {
			this.#publish();
		}
	}

	/** The person stays in the chat: hostd stops a release that waits for the turn. */
	async stay(): Promise<void> {
		await this.#do("chat_open", { peek: false });
	}

	/** hostd was asked again after a sign-in: an engine that said "signed out" no longer speaks for now. */
	signedInAgain(): void {
		const { signed_in: _, ...options } = this.options;
		this.options = options;
		this.#publish();
	}

	async stop(): Promise<void> {
		const turn = this.running;
		if (turn) this.patch(turn, { stopping: true });
		this.#publish();
		if ((await this.#do("chat_stop")) !== undefined || !turn) return;
		// It did not arrive: the turn goes on, and Stop is there to be pressed again.
		this.patch(turn, { stopping: false });
		this.#publish();
	}

	async allow(req: string, allow: boolean, always = false): Promise<void> {
		await this.#do("chat_answer", { ask: req, answer: { allow, always } });
	}

	/** The open question card, if any. */
	question(): Ask | undefined {
		return [...this.asks.values()].find((a) => a.kind === "question");
	}

	/**
	 * Answer every question of a card at once. It throws when the answer did not reach hostd, so that what was typed
	 * stays in the box.
	 */
	async reply(ask: string, answers: Record<string, string[]>): Promise<void> {
		this.answers.set(ask, answers);
		try {
			await this.#outbox.ask("chat_answer", {
				conversation: this.id,
				ask,
				answer: { answers },
			});
			this.error = undefined;
		} catch (e) {
			this.answers.delete(ask);
			if ((e as { code?: string }).code === "chat.ask_gone") this.gone(ask);
			this.#failed(e);
			throw e;
		} finally {
			this.#publish();
		}
	}

	/**
	 * No, with the person's words. An engine that takes them gets them with the no; for any other (and for an older
	 * hostd, which would drop them) they follow as the next message. It throws when the no did not arrive.
	 */
	async deny(req: string, reason = "", images: Attachment[] = []): Promise<void> {
		const inside = this.asks.get(req)?.takes_reason === true && !images.length;
		try {
			await this.#outbox.ask("chat_answer", {
				conversation: this.id,
				ask: req,
				answer: { allow: false, ...(inside && reason ? { reason } : {}) },
			});
			this.error = undefined;
		} catch (e) {
			this.#failed(e);
			throw e;
		} finally {
			this.#publish();
		}
		if (!inside && (reason || images.length)) await this.send(reason, images);
	}

	async dismiss(ask: string): Promise<void> {
		await this.#do("chat_answer", { ask, answer: { cancel: true } });
	}

	/** What the queue cards changed, one hostd operation per change. */
	async requeue(wanted: Queued[]): Promise<void> {
		const held = this.queue;
		// One still on its way to hostd has no place there to change.
		const next = wanted.filter((n) => held.some((q) => q.id === n.id));
		for (const q of held)
			if (!next.some((n) => n.id === q.id))
				await this.#do("chat_queue", { op: { do: "remove", client_id: q.id } });
		const order = held.filter((q) => next.some((n) => n.id === q.id)).map((q) => q.id);
		for (const [to, n] of next.entries()) {
			const was = held.find((q) => q.id === n.id);
			if (was && was.text !== n.text)
				await this.#do("chat_queue", {
					op: { do: "edit", client_id: n.id, text: n.text },
				});
			if (order[to] !== n.id) {
				order.splice(order.indexOf(n.id), 1);
				order.splice(to, 0, n.id);
				await this.#do("chat_queue", {
					op: { do: "move", client_id: n.id, to },
				});
			}
		}
	}

	/** A queued message back to be rewritten: its pictures first, and only then is hostd's copy removed. */
	async takeQueued(q: Queued): Promise<Attachment[]> {
		const images = await this.attachments(this.queuedImages.get(q.id) ?? []);
		const place = this.queue.findIndex((x) => x.id === q.id);
		try {
			await this.#outbox.ask("chat_queue", {
				conversation: this.id,
				op: { do: "remove", client_id: q.id },
			});
		} catch (e) {
			this.#failed(e);
			// hostd may have removed it: the words are kept here, under an id it will take again.
			if (this.words.offline(e)) {
				const id = crypto.randomUUID();
				this.#outbox.add(id, {
					message: { client_id: id, text: q.text, images: images.map(toImage) },
					at: Date.now(),
					state: "failed",
					error: this.words.error(e),
					from: q.id,
				});
			}
			this.#publish();
			throw e;
		}
		if (place >= 0) this.#place = Math.min(place, this.#place ?? place);
		return images;
	}

	/** hostd's references as what the box holds. */
	async attachments(images: WireImage[]): Promise<Attachment[]> {
		const out = [];
		for (const [n, i] of images.entries()) {
			const data = i.data ?? (await this.picture(i.hash!, false)).data;
			if (!data)
				throw Object.assign(new Error("a picture is gone"), {
					code: "chat.picture_gone",
				});
			out.push(toAttachment({ mime: i.mime, data }, n));
		}
		return out;
	}

	/** New words into the running turn. The turn that ended meanwhile takes them as the next message. */
	async steer(text: string, images: Attachment[] = []): Promise<void> {
		const message = {
			client_id: crypto.randomUUID(),
			text,
			images: images.map(toImage),
		};
		this.#place = undefined;
		this.#steering.set(message.client_id, text);
		this.#publish();
		try {
			await this.#outbox.withPictures("chat_steer", { client_id: message.client_id, text }, message.images);
			this.error = undefined;
			this.#outbox.uploaded(message.images);
		} catch (e) {
			this.#steering.delete(message.client_id);
			if (e && typeof e === "object" && "code" in e && e.code === "chat.unsupported")
				return void (await this.#send(message));
			this.#failed(e);
			throw e;
		} finally {
			this.#publish();
		}
	}

	async sendNow(q: Queued): Promise<void> {
		await this.#do("chat_steer", { client_id: q.id });
	}

	/** Ask beside the turn. A refusal is told on the question itself: nothing of it is the conversation's. */
	async ask(id: string, question: string, after?: string): Promise<Aside> {
		const topic = this.asides.find((a) => a.id === after)?.topic ?? id;
		const mine: Aside = {
			id,
			topic,
			question,
			answer: "",
			state: "waiting",
			asked_ms: Date.now(),
		};
		this.asides = placed(this.asides, mine);
		this.onchange();
		let kept: Aside;
		try {
			const args = {
				conversation: this.id,
				id,
				question,
				...(after ? { after } : {}),
			};
			kept = (await this.call<{ aside: Aside }>("chat_aside", args)).aside;
			// A push may have said more by now.
			const now = this.asides.find((a) => a.id === id);
			if (now && now !== mine) return now;
		} catch (e) {
			kept = { ...mine, state: "failed", why: this.words.error(e) };
		}
		this.asides = placed(this.asides, kept);
		this.onchange();
		return kept;
	}

	async stopAsking(id: string): Promise<void> {
		await this.#do("chat_aside_stop", { id });
	}

	async unpause(): Promise<void> {
		await this.#do("chat_queue", { op: { do: "resume" } });
	}

	async setOptions(change: { model?: string; effort?: string; mode?: string }): Promise<void> {
		const r = await this.#do<{ options: Options }>("chat_options", change);
		if (r) this.options = listed({ ...r.options, ...change });
		this.#publish();
	}

	/** Throws what hostd refused. */
	async setProfile(change: Profile): Promise<void> {
		const args = { conversation: this.id, ...change };
		this.profile = (await this.call<{ profile: Profile }>("chat_profile", args)).profile;
		this.onchange();
	}

	async switchEngine(agent: string, model: string): Promise<void> {
		if ((await this.#do("chat_switch", { agent, model })) === undefined) return;
		await this.open();
	}

	async keepDraft(text: string, images: Attachment[]): Promise<void> {
		const turn = ++this.#draftTurn;
		const held = images.map(toImage);
		this.draft = text || images.length ? { client_id: "", text, images: held } : null;
		try {
			const refs = [];
			for (const i of held) refs.push(await this.#outbox.upload(i));
			if (turn !== this.#draftTurn) return;
			await this.call("chat_draft", {
				conversation: this.id,
				text,
				images: refs,
			});
		} catch {
			// The app's own copy of the draft holds it.
		}
	}

	/**
	 * hostd's draft, for the box. One that is a message still unsent is not offered (it would be sent twice) and
	 * hostd is told to forget it.
	 */
	async keptDraft(): Promise<WireMessage | null> {
		const draft = this.draft;
		if (!draft || !(await this.#outbox.holds(draft))) return draft;
		this.draft = null;
		await this.call("chat_draft", {
			conversation: this.id,
			text: "",
			images: [],
		}).catch(() => {});
		return null;
	}

	/** What `/` starts: every command, skill and prompt of the engine. `here`: it said them in this folder. */
	commands(): Promise<Menu> {
		return this.call("chat_commands", { conversation: this.id });
	}

	async picture(hash: string, thumb: boolean): Promise<{ data?: string; media?: string; state?: string }> {
		if (hash.startsWith("local:")) return this.#outbox.picture(hash);
		return this.call("chat_picture", { conversation: this.id, hash, thumb });
	}

	/** Hand the session to a terminal. `running`: what happens to the turn that runs. */
	async release(running?: "wait" | "stop"): Promise<{ argv: string[]; cwd: string; session_id?: string }> {
		const r = await this.call<{
			argv: string[];
			cwd: string;
			session_id?: string;
		}>("chat_release", {
			conversation: this.id,
			...(running ? { running } : {}),
		});
		this.released = true;
		return r;
	}

	#remember() {
		keepCopy(this.store, {
			id: this.id,
			agent: this.agent,
			cwd: this.cwd,
			lines: this.lines,
		});
	}

	#restore() {
		if (this.heard) return;
		const held = readCopy(this.store, this.id);
		if (!held) return;
		this.agent = held.agent;
		this.cwd = held.cwd;
		this.cursor.gen = (held.lines.at(-1)?.gen as number) ?? 0;
		for (const raw of held.lines) this.apply(raw);
		// Read it again in full once hostd answers.
		this.cursor = { gen: 0, seq: 0 };
	}
}
