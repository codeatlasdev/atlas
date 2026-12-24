/**
 * The one guard of a dialog that holds typed input: `bind:open={() => open, dismiss.set}`. Escape, a click outside
 * and the ✕ of a dialog with something to lose ask first; a clean one closes at once. A Cancel button writes `open`
 * itself: it is the answer already.
 */
import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";

export function discardGuard(dirty: () => boolean, set: (open: boolean) => void) {
	let asking: Promise<void> | null = null;
	return {
		set(open: boolean) {
			if (open || !dirty()) return set(open);
			asking ??= confirmDialog(m.workbench_ask_discard_title(), {
				confirmLabel: m.capture_discard(),
				destructive: true,
			}).then((discard) => {
				asking = null;
				if (discard) set(false);
			});
		},
		/** Resolves once no question is showing: work in flight must not finish under it. */
		answered: () => asking ?? Promise.resolve(),
	};
}
