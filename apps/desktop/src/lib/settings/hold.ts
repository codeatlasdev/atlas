/**
 * A Settings page is shown whole: what decides which rows it has is read before the page appears, so nothing below a
 * late row jumps. A page (or a block of one) hands its first load to the gate around it (`PageGate.svelte`).
 */
import { getContext, setContext } from "svelte";

type Hold = (load: Promise<unknown>) => void;
const KEY = Symbol("settings-hold");

export const provideHold = (hold: Hold) => setContext(KEY, hold);

/** Call during component init; call what it returns before the first paint (in `onMount`). No gate: a no-op. */
export const useHold = (): Hold => getContext<Hold | undefined>(KEY) ?? (() => {});
