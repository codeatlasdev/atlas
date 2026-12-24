/**
 * Every document that outlives its component, by tab id (`loose:<path>` for a loose file): editor sessions and the
 * atlas.yaml buffer. Startup code reads this (tab marks, the close paths, the tree's rename), so it pulls in nothing.
 */
import { SvelteMap } from "svelte/reactivity";

export interface OpenDoc {
	/** File name, for the question about unsaved edits. */
	readonly name: string;
	/** Edits that are not on disk. */
	readonly dirty: boolean;
	/** Why the tab is marked, in words (made in the editor's chunk, not at startup). */
	readonly mark?: string | null;
	/** Write what may be written without asking (the pending autosave). */
	flush(): Promise<void>;
	/** The user's "keep my version": write over whatever is there. `false` when it did not get written. */
	keep(): Promise<boolean>;
	/** The user's "discard": nothing of the buffer is written from now on. */
	discard(): void;
	/** The file was renamed from the tree. */
	retarget?(abs: string, relPath: string): void;
}

export const docs = new SvelteMap<string, OpenDoc>();
