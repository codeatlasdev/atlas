/**
 * Owns: what the person said that hostd does not have yet: the unsent messages (on disk until hostd shows them, shared
 * with the other windows of the conversation) and the upload of their pictures.
 */
import { hydrateDraft, saveDraft, type Attachment } from "#lib/chat/draft.ts";
import type { TurnInput } from "#lib/chat/view.ts";
import type { Raw } from "./thread.ts";

export type Call = <T = unknown>(cmd: string, args: Record<string, unknown>) => Promise<T>;
export type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** `data`: bytes only this window holds yet; `hash`: hostd's copy. */
export interface WireImage {
	mime: string;
	data?: string;
	hash?: string;
	/** For the bubble while it is on its way: never sent. */
	width?: number;
	height?: number;
}

export interface WireMessage {
	client_id: string;
	text: string;
	images?: WireImage[];
	/** hostd's word that another agent wrote it. */
	from?: unknown;
}

/** A message hostd does not have yet (or has not shown): the only copy of the person's words. */
export interface Unsent {
	message: WireMessage;
	at: number;
	state: "sending" | "failed" | "unknown" | "taken";
	error?: string;
	/** Sent behind a running turn: it is the queue's, no bubble while it is on its way. */
	hidden?: boolean;
	/** Refused until the folder is trusted. */
	waiting?: boolean;
	/** Its place in the queue: the one of the message it was made from. */
	place?: number;
	/** Kept from the queue's message of this id, whose removal hostd never confirmed. */
	from?: string;
}

export const toAttachment = (i: { mime: string; data?: string }, n: number): Attachment => ({
	id: `h${n}`,
	name: `picture ${n + 1}`,
	url: `data:${i.mime};base64,${i.data}`,
});

export const toImage = (a: Attachment) => {
	const [head = "", data = ""] = a.url.split(",", 2);
	const { width, height } = a;
	return { mime: head.slice(5).split(";")[0]!, data, ...(width && height ? { width, height } : {}) };
};

/** hostd takes a picture in pieces of this many bytes: a request line is at most 1 MiB. */
const PIECE = 512 * 1024;
const UPGRADE_TRIES = 8;
const UNSENT = "atlas.chat.unsent.";

/** What hostd names a picture by. */
async function hashOf(data: string): Promise<string> {
	const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
	const sum = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
	return Array.from(sum, (b) => b.toString(16).padStart(2, "0")).join("");
}

export class Outbox {
	/** Messages hostd does not show yet, oldest first. */
	readonly unsent = new Map<string, Unsent>();
	/** The messages sent from this window, and those that are no longer anyone's to keep. */
	#mine = new Set<string>();
	#gone = new Set<string>();
	/** The unsent messages whose pictures are on the drafts' shelf. */
	#shelved = new Set<string>();
	/** Uploads by the picture's bytes, so a draft and its send take one. */
	#uploads = new Map<string, Promise<string>>();

	constructor(
		private id: string,
		private call: Call,
		private store: Store,
		private pause: (ms: number) => Promise<unknown>,
	) {
		this.#recall();
	}

	/** This window is sending `held`. */
	add(id: string, held: Unsent) {
		this.#mine.add(id);
		this.#gone.delete(id);
		this.unsent.set(id, held);
		this.keep();
	}

	/** hostd's queue still has `id`: the copy kept when its removal went unanswered is one too many. */
	queued(id: string) {
		for (const [copy, u] of this.unsent) if (u.from === id) this.remove(copy);
	}

	/** hostd has it, or the person took it back: it is nobody's to keep. `true`: it was here. */
	remove(id: string): boolean {
		this.#gone.add(id);
		const was = this.unsent.delete(id);
		if (was) this.keep();
		return was;
	}

	/** The bytes of these are hostd's now. */
	uploaded(images: WireImage[] = []) {
		for (const i of images) if (i.data) this.#uploads.delete(i.data);
	}

	/** A picture of a message still only here, by the `local:` name its bubble gave it. */
	async picture(name: string): Promise<{ data?: string; media?: string; state?: string }> {
		const [, id, n] = name.split(":");
		const message = this.unsent.get(id!)?.message;
		if (message) await this.unshelve(message);
		const image = message?.images?.[Number(n)];
		return image?.data ? { data: image.data, media: image.mime } : { state: "removed" };
	}

	bubble(id: string, held: Unsent, card: TurnInput["trust"]): TurnInput {
		const { message, state, error, waiting } = held;
		const images = message.images?.map((i, n) => ({
			hash: i.hash ?? `local:${id}:${n}`,
			mime: i.mime,
			...(i.width && i.height ? { width: i.width, height: i.height } : {}),
			bytes: Math.floor(((i.data?.length ?? 0) * 3) / 4),
			origin: "person",
		}));
		return {
			id,
			...(state === "sending" || waiting ? { phase: "queued" as const } : {}),
			sent: {
				text: message.text,
				...(images?.length ? { images } : {}),
				...(state === "taken" || waiting ? {} : { state }),
				...(error ? { error } : {}),
			},
			...(waiting && card ? { trust: card } : {}),
		};
	}

	/** Where the pictures of a message that did not go are kept. */
	#shelf = (id: string) => `unsent:${this.id}:${id}`;

	#stored(): Unsent[] {
		try {
			return JSON.parse(this.store.getItem(UNSENT + this.id) ?? "[]") as Unsent[];
		} catch {
			// Written by another version: nothing to bring back.
			return [];
		}
	}

	/**
	 * What hostd does not have, on disk: it survives the window and the app. Another window of this conversation keeps
	 * its own here too, so only what this one sent or saw leave is changed.
	 */
	keep() {
		const stored = this.#stored();
		// In the order they were said: an entry keeps its place, a new one goes last.
		const list = new Map(stored.map((u) => [u.message.client_id, u]));
		for (const id of this.#gone) list.delete(id);
		for (const [id, { message, at, state, error, from }] of this.unsent) {
			if (state === "taken") list.delete(id);
			if (state === "taken" || !(this.#mine.has(id) || list.has(id))) continue;
			// Bytes only this window holds go where drafts keep theirs.
			if (message.images?.some((i) => i.data && !i.hash) && !this.#shelved.has(id)) {
				this.#shelved.add(id);
				saveDraft(this.#shelf(id), { text: "", images: message.images.map(toAttachment) });
			}
			const images = message.images?.map(({ mime, hash }) => ({ mime, ...(hash ? { hash } : {}) }));
			list.set(id, {
				message: { ...message, ...(images ? { images } : {}) },
				at,
				state,
				...(error ? { error } : {}),
				...(from ? { from } : {}),
			});
		}
		for (const id of this.#shelved)
			if (!list.has(id)) {
				this.#shelved.delete(id);
				saveDraft(this.#shelf(id), { text: "", images: [] });
			}
		try {
			if (!list.size) this.store.removeItem(UNSENT + this.id);
			else this.store.setItem(UNSENT + this.id, JSON.stringify([...list.values()]));
		} catch {
			// Nothing fits: the bubble on screen is the copy left.
		}
	}

	#recall() {
		for (const u of this.#stored()) {
			if (u.message.images?.some((i) => !i.hash)) this.#shelved.add(u.message.client_id);
			this.unsent.set(u.message.client_id, {
				...u,
				// Nobody here can say it arrived.
				state: u.state === "sending" ? "unknown" : u.state,
			});
		}
	}

	/** Is `draft` a message still here? Its words and pictures are on screen already, with their state. */
	async holds(draft: WireMessage): Promise<boolean> {
		const images = draft.images ?? [];
		for (const { message } of this.unsent.values()) {
			if (message.text.trim() !== draft.text.trim() || (message.images?.length ?? 0) !== images.length)
				continue;
			await this.unshelve(message).catch(() => {});
			const hashes = await Promise.all((message.images ?? []).map((i) => i.hash ?? hashOf(i.data ?? "")));
			if (hashes.every((hash, n) => hash === images[n]!.hash)) return true;
		}
		return false;
	}

	/** A command that waits out a hostd that is upgrading. */
	async ask<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
		for (let n = 1; ; n++) {
			try {
				return await this.call<T>(cmd, args);
			} catch (e) {
				if ((e as { code?: string }).code !== "chat.upgrading" || n >= UPGRADE_TRIES) throw e;
				await this.pause(500);
			}
		}
	}

	/** A message from before a restart: its pictures' bytes come back from the shelf, all of them or none is sent. */
	async unshelve(message: WireMessage) {
		if (!message.images?.some((i) => !i.data && !i.hash)) return;
		const held = (await hydrateDraft(this.#shelf(message.client_id))).images;
		for (const [n, image] of message.images.entries()) {
			if (image.data || image.hash) continue;
			const url = held[n]?.url;
			if (!url) throw Object.assign(new Error("a picture is gone"), { code: "chat.picture_gone" });
			image.data = toImage(held[n]!).data;
		}
	}

	/** hostd's hash of a picture, uploading it first when only this window has it. */
	async upload(image: WireImage): Promise<{ mime: string; hash: string }> {
		if (image.hash) return { mime: image.mime, hash: image.hash };
		const data = image.data!;
		let hash = this.#uploads.get(data);
		if (!hash) {
			this.#uploads.set(data, (hash = this.#pieces(data)));
			hash.catch(() => this.#uploads.delete(data));
		}
		return { mime: image.mime, hash: await hash };
	}

	async #pieces(data: string): Promise<string> {
		const bytes = atob(data);
		const upload = crypto.randomUUID();
		for (let seq = 0; ; seq++) {
			const last = (seq + 1) * PIECE >= bytes.length;
			const r = await this.ask<{ hash?: string }>("chat_picture_put", {
				conversation: this.id,
				upload,
				seq,
				data: btoa(bytes.slice(seq * PIECE, (seq + 1) * PIECE)),
				last,
			});
			if (last) return r.hash!;
		}
	}

	/** Runs `cmd` with the pictures as hashes; one hostd dropped meanwhile is uploaded once more. */
	async withPictures<T>(cmd: string, args: Record<string, unknown>, images: WireImage[] = []): Promise<T> {
		for (let again = false; ; again = true) {
			const refs = [];
			for (const i of images) refs.push(await this.upload(i));
			try {
				return await this.ask<T>(cmd, { conversation: this.id, ...args, images: refs });
			} catch (e) {
				if (again || (e as { code?: string }).code !== "chat.picture_gone") throw e;
				const gone = (e as { args?: Raw }).args?.hash;
				for (const i of images) if (i.data && (!gone || i.hash === gone)) delete i.hash;
				this.#uploads.clear();
			}
		}
	}
}
