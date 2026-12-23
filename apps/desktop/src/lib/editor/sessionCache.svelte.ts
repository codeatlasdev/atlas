/**
 * Editor sessions outlive their component (`docs.svelte.ts`): switching worktree, Crew, a loose file or moving a tab
 * unmounts the editor, and coming back shows the same view with its history, scroll, unsaved text and conflict. A
 * session goes when its tab (or loose file) is closed; of the clean ones nobody shows, the last `KEPT` are held.
 */
import { docs } from "#lib/editor/docs.svelte.ts";
import type { EditorSession } from "#lib/editor/EditorSession.svelte.ts";
import { startQuitGuard } from "#lib/editor/quitGuard.svelte.ts";
import { loose } from "#lib/stores/loose.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

export const KEPT = 20;
/** Sessions no component shows, oldest first. */
const parked = new Map<string, EditorSession>();

const isOpen = (key: string) =>
	key.startsWith("loose:") ? loose.files.includes(key.slice(6)) : !!ws.tab(key);

/** The session of `key`, made with `make` when there is none, owned by `owner` from now on. */
export function claimSession(key: string, owner: object, make: () => EditorSession): EditorSession {
	const s = (docs.get(key) as EditorSession | undefined) ?? make();
	s.owner = owner;
	parked.delete(key);
	return s;
}

/** The view is up: from here the session outlives its component. */
export function holdSession(key: string, s: EditorSession) {
	docs.set(key, s);
}

/** The component of `owner` is going away. A later `claimSession` (a tab moved to another pane) wins. */
export function releaseSession(key: string, s: EditorSession, owner: object, beforeClose?: () => void) {
	if (s.owner !== owner) return;
	s.owner = undefined;
	beforeClose?.();
	if (!s.view || docs.get(key) !== s) return void s.dispose();
	parked.set(key, s);
	if (!isOpen(key)) return void forget(key, s);
	void s.save();
	trim();
}

function trim() {
	let clean = [...parked].filter(([, s]) => !s.dirty && !s.conflict);
	for (const [key, s] of clean.slice(0, Math.max(0, clean.length - KEPT))) void forget(key, s);
}

/** Drop a session nobody shows; one with edits that could not be written stays (the quit guard asks about it). */
async function forget(key: string, s: EditorSession) {
	await s.save();
	if (s.dirty || s.owner) return;
	parked.delete(key);
	if (docs.get(key) === s) docs.delete(key);
	await s.dispose();
}

startQuitGuard();

$effect.root(() => {
	$effect(() => {
		// Read what `isOpen` reads, so closing a tab (or a loose file) nobody shows drops its session.
		void [ws.doc.tabs.length, loose.files.length];
		for (const [key, s] of parked) if (!isOpen(key)) void forget(key, s);
	});
});
