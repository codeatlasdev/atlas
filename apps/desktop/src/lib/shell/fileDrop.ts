/**
 * Owns: which part of the window takes files dropped from the system. Tauri gives a native drop to the window and not to
 * an element, so the one listener (the sidebar's) asks here first; what nobody takes does what it always did.
 */
import type { Attachment } from "svelte/attachments";

export interface FileTaker {
	/** Files are held over it, or no longer. */
	over: (on: boolean) => void;
	drop: (paths: string[]) => void;
	/** `false`: it takes nothing now. */
	takes?: () => boolean;
}

const takers = new Map<HTMLElement, FileTaker>();
let current: FileTaker | undefined;

export const takesFiles =
	(taker: FileTaker): Attachment<HTMLElement> =>
	(node) => {
		takers.set(node, taker);
		return () => {
			takers.delete(node);
			if (current === taker) current = undefined;
		};
	};

/** The innermost one under a point of the page, in CSS pixels. */
function takerAt(x: number, y: number): FileTaker | undefined {
	for (let el: Element | null = document.elementFromPoint(x, y); el; el = el.parentElement) {
		const taker = takers.get(el as HTMLElement);
		if (taker) return taker.takes?.() === false ? undefined : taker;
	}
	return undefined;
}

type Drag =
	| { type: "enter" | "over" | "drop"; position: { x: number; y: number }; paths?: string[] }
	| { type: "leave" };

/** Tells whoever is under the pointer. `true`: the drop is theirs. A Tauri position is in physical pixels. */
export function filesDragged(drag: Drag, dpr: number): boolean {
	const under = drag.type === "leave" ? undefined : takerAt(drag.position.x / dpr, drag.position.y / dpr);
	const over = drag.type === "drop" ? undefined : under;
	if (over !== current) {
		current?.over(false);
		current = over;
		over?.over(true);
	}
	if (drag.type !== "drop" || !under) return false;
	under.drop([...new Set(drag.paths)]);
	return true;
}
