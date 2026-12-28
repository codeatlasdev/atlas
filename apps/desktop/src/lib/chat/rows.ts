/**
 * Owns: the turns of a conversation as the one list of rows the transcript windows. A turn that did not change keeps its
 * row objects, so a delta derives one turn, not the whole history.
 */
import type { Turn } from "./model.ts";
import { viewTurn, type Block, type Header, type Live, type TurnInput, type ViewOptions } from "./view.ts";

/** A turn as a place holds it: what it knows (`input`, a new object when it changes) and its events. */
export interface TurnData {
	input: TurnInput;
	turn?: Turn | undefined;
}

export type Row = { key: string; turn: string; quiet?: boolean } & (
	| { kind: "header"; header: Header }
	| { kind: "block"; block: Block }
	| { kind: "live"; live: Live }
	| { kind: "band"; band: { turns: number; files: number } }
);

interface Held {
	turn: Turn | undefined;
	keepOpen: boolean;
	offline: boolean;
	docked: boolean;
	folder: string | undefined;
	rows: Row[];
}

function rowsOf({ input, turn }: TurnData, o: ViewOptions): Row[] {
	const view = viewTurn(turn, input, o);
	const id = view.id;
	const rows: Row[] = view.blocks.map((block) => ({
		key: `${id}:${block.key}`,
		turn: id,
		kind: "block",
		block,
		...(block.kind === "fold" || block.kind === "stage" ? { quiet: true } : {}),
	}));
	if (view.header) {
		const after =
			view.blocks.findIndex((b) => b.kind === "sent") + 1 || (view.blocks[0]?.kind === "before" ? 1 : 0);
		// A settled turn that folded says its time on the fold line; a second line would repeat it.
		if (!view.blocks.some((b) => b.kind === "fold" && view.header!.state === "worked"))
			rows.splice(after, 0, {
				key: `${id}:head`,
				turn: id,
				kind: "header",
				header: view.header,
				quiet: true,
			});
	}
	if (view.live) rows.push({ key: `${id}:live`, turn: id, kind: "live", live: view.live, quiet: true });
	return rows;
}

export function createRows(): (turns: readonly TurnData[], o: ViewOptions) => Row[] {
	const held = new WeakMap<TurnInput, Held>();
	return (turns, o) => {
		const keepOpen = o.keepOpen === true;
		const offline = o.offline === true;
		const docked = o.docked === true;
		const { folder } = o;
		const out: Row[] = [];
		for (const data of turns) {
			let h = held.get(data.input);
			if (
				!h ||
				h.turn !== data.turn ||
				h.keepOpen !== keepOpen ||
				h.offline !== offline ||
				h.docked !== docked ||
				h.folder !== folder
			) {
				h = { turn: data.turn, keepOpen, offline, docked, folder, rows: rowsOf(data, o) };
				held.set(data.input, h);
			}
			for (const row of h.rows) out.push(row);
		}
		return out;
	};
}
