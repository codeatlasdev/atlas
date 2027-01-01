/** Owns: the pictures of a conversation as one ordered list (the viewer walks it), and how big one is drawn. Pure. */
import { inFolder } from "./folder.ts";
import type { TurnData } from "./rows.ts";
import { filesOf } from "./view.ts";
import type { FileDelta, PictureRef } from "./wire.ts";

export interface Shot {
	picture: PictureRef;
	/** When it was taken (ms), and by which tool, where an event said. */
	at?: number;
	tool?: string;
}

/** Every picture, in the order it happened: the person's own first, then each turn's. The same bytes once per turn. */
export function conversationPictures(turns: readonly TurnData[]): Shot[] {
	const out: Shot[] = [];
	for (const { input, turn } of turns) {
		const sent = input.sent;
		for (const picture of sent?.images ?? []) out.push({ picture, ...(sent?.at ? { at: sent.at } : {}) });
		const tools = new Map<string, string>();
		for (const i of turn?.items ?? []) {
			if (i.kind === "tool") tools.set(i.id, i.tool);
			if (i.kind === "said") for (const picture of i.images) out.push({ picture, at: i.at });
			if (i.kind !== "picture") continue;
			const tool = i.callId ? tools.get(i.callId) : undefined;
			out.push({ picture: i.picture, at: i.at, ...(tool ? { tool } : {}) });
		}
	}
	return out;
}

const perTurn = new WeakMap<object, FileDelta[]>();

/** Every file the conversation changed, the last touched first. A turn that did not change is not read again. */
export function changedFiles(turns: readonly TurnData[], folder?: string): FileDelta[] {
	const by = new Map<string, FileDelta>();
	for (const { turn } of turns) {
		if (!turn) continue;
		let files = perTurn.get(turn);
		if (!files)
			perTurn.set(turn, (files = filesOf(inFolder(turn.items, folder).filter((i) => i.kind === "tool"))));
		for (const f of files) {
			const first = by.get(f.path);
			by.delete(f.path);
			by.set(f.path, first?.op === "added" && f.op === "edited" ? { ...f, op: "added" } : f);
		}
	}
	return [...by.values()].reverse();
}

/**
 * What "before and after" compares for one picture: it and the one of the same target taken before it; for the first
 * of a target, it and the last one.
 */
export function pairOf(all: readonly Shot[], index: number): [Shot, Shot] | undefined {
	const current = all[index];
	const target = current?.picture.target;
	if (!current || !target) return undefined;
	const same = (s: Shot) => s.picture.target === target;
	const earlier = all.slice(0, index).findLast(same);
	if (earlier) return [earlier, current];
	const later = all.slice(index + 1).findLast(same);
	return later && [current, later];
}

/** What a running turn's newest picture is compared with: the one of the same target taken before it, if it shows. */
export function beforeOf(history: readonly PictureRef[], shown: PictureRef): PictureRef | undefined {
	if (!shown.target || shown.state) return undefined;
	const at = history.findIndex((p) => p.hash === shown.hash);
	return history.slice(0, Math.max(0, at)).findLast((p) => p.target === shown.target && !p.state);
}

/** The box a picture is reserved in before its bytes: contained, never upscaled, 16:10 when the size is unknown. */
export function box(picture: PictureRef, maxWidth: number, maxHeight: number) {
	const width = picture.width || 16 * 40;
	const height = picture.height || 10 * 40;
	const scale = Math.min(1, maxWidth / width, maxHeight / height);
	return { width: Math.round(width * scale), height: Math.max(1, Math.round(height * scale)) };
}

/** A tile of the strip: 56 high, as wide as the shape asks between 40 and 120. */
export const tileWidth = (picture: PictureRef) =>
	// One that cannot be shown needs room to say so.
	Math.round(
		Math.min(
			120,
			Math.max(
				picture.state ? 76 : 40,
				picture.width && picture.height ? (56 * picture.width) / picture.height : 90,
			),
		),
	);
