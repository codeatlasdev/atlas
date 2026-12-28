<script lang="ts">
	/**
	 * ReadAloudToggle — in the message box: the per-device "Read replies aloud" switch (off by default) and, while a
	 * reply is being spoken, the "Speaking" indicator with its stop button. "Speaking" is about the reply the shell is
	 * reading; the microphone's "Microphone is on" lives with the microphone and is never the same thing.
	 */
	import { toast } from "@codeatlasdev/ui";
	import { Square, Volume2, VolumeX } from "@lucide/svelte";
	import type { ChatState } from "./chat.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		chat: ChatState;
	}

	let { chat }: Props = $props();

	const speech = $derived(chat.speech);
	const on = $derived(chat.readsAloud());
	const unavailable = $derived(speech.available === false);
</script>

<span class="read-aloud">
	<button
		type="button"
		class="toggle"
		class:on
		role="switch"
		aria-checked={on}
		aria-label={m.crew_voice_read_aloud()}
		aria-disabled={unavailable}
		title={unavailable ? m.crew_voice_read_aloud_unavailable() : m.crew_voice_read_aloud_tip()}
		onclick={() =>
			unavailable ? void toast.info(m.crew_voice_read_aloud_unavailable()) : void chat.setReadAloud(!on)}
	>
		{#if unavailable}<VolumeX size={15} aria-hidden="true" />{:else}<Volume2
				size={15}
				aria-hidden="true"
			/>{/if}
	</button>
	{#if speech.speaking}
		<span class="speaking" data-speaking>
			<span class="bars" aria-hidden="true"><i></i><i></i><i></i></span>
			{m.crew_voice_speaking()}
			<button
				type="button"
				class="stop"
				aria-label={m.crew_voice_speaking_stop()}
				title={m.crew_voice_speaking_stop()}
				onclick={() => speech.stop()}
			>
				<Square size={10} aria-hidden="true" />
			</button>
		</span>
	{/if}
	<span class="sr-only" role="status" aria-live="polite">{speech.announce}</span>
</span>

<style>
	.read-aloud {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.toggle {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		border: 0;
		border-radius: 50%;
		background: none;
		color: inherit;
		cursor: default;
	}
	.toggle:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.toggle.on {
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--crew, var(--ca-brand-main)) 24%, transparent);
	}
	.toggle:focus-visible,
	.stop:focus-visible {
		outline: 2px solid color-mix(in oklab, var(--crew, var(--ca-brand-main)) 60%, transparent);
		outline-offset: 1px;
	}
	.toggle[aria-disabled="true"] {
		opacity: 0.55;
	}
	.speaking {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		color: var(--ca-text-primary);
	}
	.bars {
		display: inline-flex;
		align-items: flex-end;
		gap: 2px;
		height: 10px;
	}
	.bars i {
		width: 2px;
		height: 10px;
		transform: scaleY(0.6);
		transform-origin: bottom;
		background: currentColor;
		border-radius: 1px;
	}
	@media (prefers-reduced-motion: no-preference) {
		.bars i {
			animation: bar 0.9s ease-in-out infinite;
		}
		.bars i:nth-child(2) {
			animation-delay: 0.15s;
		}
		.bars i:nth-child(3) {
			animation-delay: 0.3s;
		}
	}
	@keyframes bar {
		50% {
			transform: scaleY(1);
		}
	}
	.stop {
		width: 20px;
		height: 20px;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		padding: 0;
		border-radius: 50%;
		border: 0.5px solid var(--ca-outline-subtle);
		background: none;
		color: inherit;
		cursor: default;
	}
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip: rect(0 0 0 0);
	}
</style>
