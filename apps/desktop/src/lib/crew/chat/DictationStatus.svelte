<!-- What the microphone is doing, over the message box: listening with its level, the live words, or why it failed. -->
<script lang="ts">
	import { X } from "@lucide/svelte";
	import type { Dictation } from "#lib/crew/voice/dictation.svelte.ts";
	import { clock } from "#lib/crew/voice/key.ts";
	import { dictationKey } from "#lib/crew/voice/mode.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { dictation }: { dictation: Dictation } = $props();
</script>

{#if dictation.busy || dictation.error}
	<div class="dictation">
		{#if dictation.busy}
			<div class="dictation-row">
				{#if dictation.listening}
					<span class="mic-live" data-mic-live>
						<span class="dot" aria-hidden="true"></span>{m.crew_voice_mic_live()}
					</span>
					<span class="elapsed">{clock(dictation.elapsedMs)}</span>
					<span class="meter" aria-hidden="true"><i style:transform="scaleX({dictation.level})"></i></span>
				{:else if dictation.phase === "starting"}
					<span>{m.crew_voice_starting()}</span>
				{:else}
					<span>{m.crew_voice_transcribing()}</span>
				{/if}
				<span class="engine" data-dictation-engine>
					{m.crew_voice_engine({ engine: dictation.engine })}
				</span>
			</div>
			{#if dictation.partial}
				<p class="preview" data-dictation-preview aria-hidden="true">{dictation.partial}</p>
			{/if}
			{#if dictation.listening}
				<p class="hint">
					{dictationKey.mode === "hold" ? m.crew_voice_hint_hold() : m.crew_voice_hint_tap()}
				</p>
			{/if}
		{:else if dictation.error}
			<div class="dictation-error" role="alert">
				<span>{dictation.error.text}</span>
				{#if dictation.error.action === "settings"}
					<button class="link" onclick={() => dictation.openSettings()}>
						{m.settings_capture_permission_open_settings()}
					</button>
				{:else if dictation.error.action === "retry"}
					<button class="link" onclick={() => dictation.retry()}>
						{m.crew_onboarding_connect_step_action_retry()}
					</button>
				{/if}
				<button class="link" aria-label={m.crew_voice_dismiss()} onclick={() => dictation.clearError()}>
					<X size={11} />
				</button>
			</div>
		{/if}
	</div>
{/if}
<!-- Start, stop, auto-stop and the insertion, said once each for a screen reader. -->
<div class="sr-only" role="status" aria-live="polite">{dictation.announce}</div>

<style>
	.dictation {
		display: flex;
		flex-direction: column;
		gap: 4px;
		margin: 0 6px 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.dictation-row {
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
	}
	.mic-live {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-weight: 600;
		color: var(--ca-semantic-error);
	}
	.dot {
		width: 8px;
		height: 8px;
		border-radius: 50%;
		background: var(--ca-semantic-error);
	}
	@media (prefers-reduced-motion: no-preference) {
		.dot {
			animation: mic-pulse 1.4s ease-in-out infinite;
		}
		.meter i {
			transition: transform 60ms linear;
		}
	}
	@keyframes mic-pulse {
		50% {
			opacity: 0.35;
		}
	}
	.elapsed {
		font-variant-numeric: tabular-nums;
	}
	.meter {
		flex: none;
		width: 72px;
		height: 4px;
		border-radius: 2px;
		overflow: hidden;
		background: color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
	}
	.meter i {
		display: block;
		height: 100%;
		background: var(--ca-semantic-error);
		transform-origin: left center;
		transform: scaleX(0);
	}
	.engine {
		margin-left: auto;
	}
	/* The live words, before the engine has the final text: dimmed, the box itself stays what it was. */
	.preview {
		margin: 0;
		font-size: 13.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
		opacity: 0.75;
		font-style: italic;
		max-height: 4.4em;
		overflow-y: auto;
	}
	.hint {
		margin: 0;
		font-size: 11px;
		color: var(--ca-text-tertiary, var(--ca-text-secondary));
	}
	.dictation-error {
		display: flex;
		align-items: center;
		gap: 10px;
		flex-wrap: wrap;
		color: var(--ca-semantic-error);
	}
	.link {
		background: none;
		border: none;
		padding: 2px 4px;
		color: var(--ca-text-primary);
		text-decoration: underline;
		cursor: default;
		font: inherit;
	}
	.sr-only {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip: rect(0 0 0 0);
	}
</style>
