<!-- The microphone of the message box: hold to talk, or press it from the keyboard. -->
<script lang="ts">
	import { Mic, Square } from "@lucide/svelte";
	import type { Dictation } from "#lib/crew/voice/dictation.svelte.ts";
	import { DICTATION_STROKE, endsDictationHold } from "#lib/crew/voice/key.ts";
	import { IS_MAC, label as keyLabel } from "#lib/keys.ts";
	import { m } from "#lib/i18n/m.ts";
	import type { holdMic } from "./dictationKeys.ts";

	let {
		dictation,
		mic,
		unsupported = false,
		disabled = false,
	}: {
		dictation: Dictation;
		mic: ReturnType<typeof holdMic>;
		/** The crew server cannot transcribe (it predates dictation): the microphone is off, and says why. */
		unsupported?: boolean;
		disabled?: boolean;
	} = $props();

	const shortcut = keyLabel(DICTATION_STROKE, IS_MAC);
</script>

<svelte:window onkeyup={(e) => endsDictationHold(e) && mic.letGo("key")} />

<button
	type="button"
	class="mic"
	class:live={dictation.listening}
	aria-label={unsupported
		? m.crew_voice_unsupported()
		: dictation.listening
			? m.crew_voice_stop()
			: m.crew_voice_dictate()}
	title={unsupported ? m.crew_voice_unsupported() : m.crew_voice_dictate_tip({ shortcut })}
	disabled={disabled || unsupported || dictation.phase === "transcribing"}
	onpointerdown={mic.down}
	onpointerup={() => mic.letGo("pointer")}
	onpointercancel={() => mic.letGo("pointer")}
	onkeydown={(e) => void mic.keys(e)}
	onclick={mic.click}
>
	{#if dictation.listening}<Square size={13} />{:else}<Mic size={15} />{/if}
</button>

<style>
	.mic {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		border: 0;
		border-radius: 50%;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
		/* Held with the pointer: no text selection, no touch panning, no long-press menu. */
		user-select: none;
		touch-action: none;
	}
	.mic:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.mic:disabled {
		opacity: 0.4;
	}
	/* Red and a stop square: the state is never colour alone. */
	.mic.live {
		color: var(--ca-semantic-error-contrast, #fff);
		background: var(--ca-semantic-error);
	}
</style>
