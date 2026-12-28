/**
 * Owns: how the message box's microphone is held: the chord, the pointer and Escape. A hold ends only by what began it.
 */
import type { Dictation, Target } from "#lib/crew/voice/dictation.svelte.ts";
import { isDictationKey } from "#lib/crew/voice/key.ts";
import { IS_MAC } from "#lib/keys.ts";

export function holdMic(dictation: Dictation, target: Target, unsupported: () => boolean) {
	/** What is holding the microphone down, so only its own release lets go. */
	let heldBy: "key" | "pointer" | null = null;
	return {
		/** Escape and the microphone chord. True when the key was ours. */
		keys(e: KeyboardEvent): boolean {
			if (isDictationKey(e, IS_MAC)) {
				e.preventDefault();
				if (!e.repeat && !unsupported()) {
					heldBy = "key";
					dictation.press(target);
				}
				return true;
			}
			if (e.key !== "Escape") return false;
			const ours = dictation.busy
				? (dictation.cancel(), true)
				: dictation.error
					? (dictation.clearError(), true)
					: dictation.restore();
			if (ours) {
				e.preventDefault();
				e.stopPropagation();
			}
			return ours;
		},
		down(e: PointerEvent) {
			if (e.button !== 0 || unsupported()) return;
			// Keep the focus and the selection in the box; keep getting the release if it happens outside the button.
			e.preventDefault();
			(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
			heldBy = "pointer";
			dictation.press(target);
		},
		letGo(by: "key" | "pointer") {
			if (heldBy !== by) return;
			heldBy = null;
			dictation.letGo();
		},
		/** A click with no pointer is the keyboard (Space or Enter); a pointer press already acted. */
		click(e: MouseEvent) {
			if (e.detail === 0) dictation.toggle(target);
		},
	};
}
