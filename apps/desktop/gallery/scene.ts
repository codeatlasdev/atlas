/** A scene is one screen, happy: the real component and what the backend answers. The runner derives the rest. */
import type { Component } from "svelte";

/** How a state changes what a scene hands the component itself: a file's text, a model's or a host's value. */
export interface Derive {
	text(file: string): string;
	data<T>(value: T): T;
}

export interface Scene {
	// The component under test takes its own props; a scene is not where they are typed.
	component: () => Promise<{ default: Component<any> }>;
	/**
	 * A function when a prop is content that the states should change too (a file, an agent's question): pass it
	 * through the app's own parser, so what that parser removes is removed.
	 */
	props?: Record<string, unknown> | ((derive: Derive) => Record<string, unknown>);
	/** Command name → the answer, or a function of its arguments (to remember what was saved). */
	backend: Record<string, unknown>;
	/** Runs once before the component mounts: what the app would have loaded already. Not awaited. */
	setup?: () => unknown;
	/** The class of the element the app wraps this component in, when its styles hang from it. */
	frame?: string;
	/** The classes of the elements between that one and the component, outermost first. */
	inside?: string[];
	/** An overlay: what opens it. Leaving is then Escape, and coming back is this again. */
	open?: () => void;
}

export const scene = (s: Scene): Scene => s;
