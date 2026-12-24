/** A scene is one screen, happy: the real component and what the backend answers. The runner derives the rest. */
import type { Component } from "svelte";

export interface Scene {
	// The component under test takes its own props; a scene is not where they are typed.
	component: () => Promise<{ default: Component<any> }>;
	props?: Record<string, unknown>;
	/** Command name → the answer, or a function of its arguments (to remember what was saved). */
	backend: Record<string, unknown>;
	/** Runs once before the component mounts: what the app would have loaded already. Not awaited. */
	setup?: () => unknown;
	/** An overlay: what opens it. Leaving is then Escape, and coming back is this again. */
	open?: () => void;
}

export const scene = (s: Scene): Scene => s;
