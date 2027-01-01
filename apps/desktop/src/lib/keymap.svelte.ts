/**
 * Named commands + a configurable keymap (Zed keystroke syntax: `cmd-shift-p`,
 * `alt-cmd-y`, `ctrl-\``). Defaults follow Zed; `keymap` in settings.json overrides
 * them per keystroke (`null` unbinds). The command palette lists every command with
 * its current binding.
 */
import { api } from "#lib/api.ts";
import { modalOpen, recordingKeys } from "#lib/modalOpen.ts";
import {
	IS_MAC,
	bindingsOf,
	defaultKeymap,
	label,
	merge,
	normalize,
	rebind,
	strokesOf,
	unbind,
} from "#lib/keys.ts";
import { termTakesKey } from "#lib/stores/termFocus.svelte.ts";

/** What fills the main column (`lib/shell/surface.ts`). The sidebar is there with every one of them. */
export type Surface =
	"projects" | "agents" | "project" | "waiting" | "computers" | "crew" | "file" | "channel";

/** Every surface, the workbench alone, and the two that hold a file editor. */
export const IDE: readonly Surface[] = [
	"projects",
	"agents",
	"project",
	"waiting",
	"computers",
	"crew",
	"file",
	"channel",
];
export const PROJECTS: readonly Surface[] = ["projects"];
export const EDITORS: readonly Surface[] = ["projects", "file"];

export interface Command {
	id: string;
	label: string;
	run: () => void;
	/**
	 * Where the command means something. Elsewhere it is inert, whatever its key or menu item: a command that acts on a
	 * tab, a pane or a terminal must never reach one that is not on screen.
	 */
	on: readonly Surface[] | "anywhere";
	/** Also runs with a dialog open (only closing does). */
	overModal?: boolean;
	/** Hidden from the palette and inert while false. */
	when?: () => boolean;
}

let currentSurface = (): Surface => "projects";
export const setSurface = (surface: () => Surface) => void (currentSurface = surface);

/** Does `c` mean something on the surface on screen? */
export const appliesHere = (c: Command) => !Array.isArray(c.on) || c.on.includes(currentSurface());

const available = (c: Command) => appliesHere(c) && (c.when?.() ?? true);

/** May `c` run under the layers on screen? A shortcut being recorded takes every key. */
const reachable = (c: Command) => !modalOpen() || (!!c.overModal && !recordingKeys());

/**
 * Commands named by a message (`label: () => m.some_key()`). `label` becomes a getter, read each time the palette
 * or the shortcut list shows it, so a language switch reaches commands that were registered at startup.
 */
export function named(list: (Omit<Command, "label"> & { label: () => string })[]): Command[] {
	return list.map((c) => ({
		...c,
		get label() {
			return c.label();
		},
	}));
}

const commands = new Map<string, Command>();

/** Register commands; returns an unregister function. */
export function register(list: Command[]): () => void {
	for (const c of list) commands.set(c.id, c);
	return () => list.forEach((c) => commands.get(c.id) === c && commands.delete(c.id));
}

/** Every registered command, including those whose `when` is currently false. */
export function registeredCommands(): Command[] {
	return [...commands.values()];
}

export function allCommands(): Command[] {
	return [...commands.values()].filter(available);
}

const RECENT_KEY = "atlas.recentCommands";
const RECENT_MAX = 5;

/** Most recently run command ids (palette shows them first), persisted per app. */
export const recent = $state<{ ids: string[] }>({
	ids: (() => {
		try {
			const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
			return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, RECENT_MAX) : [];
		} catch {
			return [];
		}
	})(),
});

/** Remember `id` as the latest command run from the palette or a key. */
export function noteRun(id: string) {
	recent.ids = [id, ...recent.ids.filter((x) => x !== id)].slice(0, RECENT_MAX);
	localStorage.setItem(RECENT_KEY, JSON.stringify(recent.ids));
}

/** Run a registered command by id (no-op when unknown, not available here or under a modal). */
export function runCommand(id: string) {
	const c = commands.get(id);
	if (c && reachable(c) && available(c)) (noteRun(id), c.run());
}

/** User overrides from settings.json `keymap`. */
export const keymap = $state<{ user: Record<string, string | null> }>({ user: {} });

/** Adopt the `keymap` object of a settings document (anything else = no overrides). */
function adopt(settings: { keymap?: unknown }) {
	const k = settings.keymap;
	keymap.user = k && typeof k === "object" ? (k as Record<string, string | null>) : {};
}

export async function loadKeymap() {
	adopt(await api.settings());
}

export async function saveKeymap(next: Record<string, string | null>) {
	adopt(await api.settingsPatch({ keymap: next }));
}

/** Bind `stroke` to `id`; resolves to the command that lost the key, if any. `null`: invalid stroke. */
export async function bindKey(id: string, stroke: string): Promise<{ displaced?: string } | null> {
	const r = rebind(defaultKeymap(), keymap.user, id, stroke);
	if (!r) return null;
	await saveKeymap(r.keymap);
	return { displaced: r.displaced };
}

export const unbindKey = (id: string) => saveKeymap(unbind(defaultKeymap(), keymap.user, id));

/** Drop every override: back to the default keymap. */
export const resetKeymap = () => saveKeymap({});

/** Stroke labels bound to a command (`["⌘B"]`). */
export function bindingLabels(id: string, mac = IS_MAC): string[] {
	return bindingsOf(id, merge(defaultKeymap(mac), keymap.user)).map((k) => label(k, mac));
}

/** First binding of a command, as a label. */
export function shortcutFor(id: string, mac = IS_MAC): string | undefined {
	for (const [k, v] of merge(defaultKeymap(mac), keymap.user)) if (v === id) return label(k, mac);
}

/** A stroke the focused surface takes ahead of the app's command for it (⌘L and ⌘R in a browser tab). */
type SurfaceKeys = (stroke: string) => (() => void) | undefined;
let surfaceKeys: SurfaceKeys = () => undefined;
export const setSurfaceKeys = (keys: SurfaceKeys) => void (surfaceKeys = keys);

/** The surface's action for `stroke`, unless the user bound a command of their own to it. */
function surfaceAction(stroke: string) {
	if (Object.entries(keymap.user).some(([k, v]) => v && normalize(k) === stroke)) return undefined;
	return surfaceKeys(stroke);
}

/** Does the focused surface take `stroke` now? */
export const surfaceClaims = (stroke: string) => !!surfaceAction(stroke);

/**
 * The key that runs `id` from where the focus is now, or nothing when none does: a binding the focused terminal or
 * browser tab keeps is skipped (⌘K clears a terminal, so Jump shows ⇧⌘K there). Settings lists every binding instead.
 */
export function liveShortcut(id: string, mac = IS_MAC): string | undefined {
	const c = commands.get(id);
	if (c && !appliesHere(c)) return;
	for (const k of bindingsOf(id, merge(defaultKeymap(mac), keymap.user)))
		if (!surfaceAction(k) && !termTakesKey(k, mac)) return label(k, mac);
}

/**
 * Run the command bound to `stroke` (canonical spelling); several strokes are tried in order, the first command
 * that runs wins (off macOS a Ctrl chord can mean a ⌘ binding or a ⌃ one, see keys.ts `strokesOf`). `true` =
 * handled. The one resolution path of a key: the window handler and keys forwarded from a browser page
 * (`browserKeys.ts`) both end here.
 */
export function dispatchStroke(strokes: string | null | readonly string[]): boolean {
	// A modal owns the keyboard: the page behind it is inert, so its shortcuts are too (the layer's own Esc and Tab
	// are handled by the kit before this runs). Closing still reaches it (`overModal`).
	if (!strokes) return false;
	const effective = merge(defaultKeymap(), keymap.user);
	for (const s of typeof strokes === "string" ? [strokes] : strokes) {
		const own = modalOpen() ? undefined : surfaceAction(s);
		if (own) {
			own();
			return true;
		}
		const id = effective.get(s);
		const c = id ? commands.get(id) : undefined;
		if (!c || !reachable(c) || !available(c)) continue;
		noteRun(c.id);
		c.run();
		return true;
	}
	return false;
}

/**
 * Run the command bound to this key event. `true` = handled. `ownedByFocus` lets the focused
 * surface keep a chord (a GPU terminal claims ⇧⌘D for split-down like Ghostty, not "Changes").
 */
export function dispatch(e: KeyboardEvent, ownedByFocus?: (e: KeyboardEvent) => boolean): boolean {
	if (ownedByFocus?.(e)) return false;
	return dispatchStroke(strokesOf(e));
}
