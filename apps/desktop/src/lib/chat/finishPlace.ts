/** Owns: what the place lets the result card of a turn do. A place that gives nothing gets a card with no actions. */
import { getContext, setContext } from "svelte";
import type { FileDiff } from "#lib/api.ts";

export interface FinishPlace {
	/** The newest turn's card alone says what runs now and offers review and commit. */
	latest: (turn: string) => boolean;
	services: () => { name: string; url: string }[];
	open: (url: string) => void;
	review: () => void;
	commit: () => void;
	openFile: (path: string) => void;
	/** The file's change as git sees it now. */
	diff: (path: string) => Promise<FileDiff[]>;
}

const KEY = Symbol("chat-finish");
export const provideFinish = (place: FinishPlace) => void setContext(KEY, place);
export const finishPlace = () => getContext<FinishPlace | undefined>(KEY);
