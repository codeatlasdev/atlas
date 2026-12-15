<script lang="ts">
	/**
	 * RecruitPanel — hiring a crewmate as a short chat with the big living face, which dresses up as you answer. It
	 * ends in an offer card; nothing exists on the crew server until Recruit. Cancel (or leaving) creates nothing.
	 * The crew workspace mounts it for `crewNav.panel` of kind recruit.
	 */
	import { tick, untrack } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { ArrowUp } from "@lucide/svelte";
	import CrewTyping from "#lib/crew/CrewTyping.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { charCount } from "#lib/crew/crewSetup.ts";
	import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { msgIn, msgOut, optionIn } from "#lib/crew/motion.ts";
	import "#lib/crew/chat/chat.css";
	import { m } from "#lib/i18n/m.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import OfferCard from "./OfferCard.svelte";
	import { RecruitFlow, type RecruitSeed } from "./recruit.svelte.ts";

	let { seed, onclose }: { seed: RecruitSeed; onclose: () => void } = $props();

	// A new seed (another click on a Recruit button while this is open) starts the conversation over.
	const flow = $derived.by(() => {
		const s = seed;
		return untrack(
			() =>
				new RecruitFlow(
					s,
					ws.doc.worktrees.map((w) => ({ name: w.name, path: w.path, branch: w.branch || undefined })),
				),
		);
	});

	$effect(() => {
		const f = flow;
		void f.init().then(() => {
			// No server engine is ready: the onboarding sets one up instead.
			if (f.noEngine) {
				onclose();
				replayCrewOnboarding();
			}
		});
		return () => f.dispose();
	});

	const q = $derived(flow.question);
	const faceState = $derived(flow.hello ? "needs_you" : flow.typing || flow.busy ? "working" : "idle");

	let thread = $state<HTMLElement>();
	let box = $state<HTMLTextAreaElement>();
	$effect(() => {
		void [flow.messages.length, flow.question, flow.typing, flow.step, flow.error];
		void tick().then(() => thread?.scrollTo({ top: thread.scrollHeight }));
	});
	$effect(() => {
		void [flow.focusInput, flow.question];
		void tick().then(() => box?.focus());
	});

	function send() {
		void flow.answer({ text: flow.input });
	}
	function key(e: KeyboardEvent) {
		if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
			e.preventDefault();
			send();
		}
	}
</script>

<section class="recruit chat-col" aria-label={m.crew_recruit_title()} style:--crew={flow.draft.look.color}>
	<header class="top">
		<div class="stage">
			<CrewmateFace
				seed={flow.faceSeed}
				look={flow.draft.look}
				state={faceState}
				size={132}
				track
				react={flow.react}
			/>
		</div>
		<h2>{m.crew_recruit_title()}</h2>
		<Button variant="ghost" size="sm" onclick={onclose} disabled={flow.step === "offer" && flow.busy}>
			{m.common_action_cancel()}
		</Button>
	</header>

	<div class="thread" bind:this={thread} aria-live="polite">
		{#each flow.messages as msg, i (i)}
			{#if msg.kind === "crewmate"}
				<div class="msg-in" in:msgIn>
					<div class="msg-in-body"><div class="bubble in">{msg.text}</div></div>
				</div>
			{:else}
				<div class="msg-out" in:msgOut><div class="bubble out">{msg.text}</div></div>
			{/if}
		{/each}

		{#if flow.typing}
			<div class="msg-in typing" in:msgIn>
				<CrewTyping
					seed={flow.faceSeed}
					look={flow.draft.look}
					label={m.crew_chat_setup_conversation_thinking()}
				/>
			</div>
		{/if}

		{#if q}
			<div class="msg-in" in:msgIn>
				<div class="msg-in-body">
					<div class="bubble in">{q.text}</div>
					{#if q.options}
						<div class="ask-card setup-ask">
							{#each q.options as opt, oi (opt.id)}
								<button
									class="ask-option"
									in:optionIn={{ index: oi }}
									disabled={flow.busy}
									onclick={() => void flow.answer({ option: opt.id })}
								>
									<span class="ask-key">{String.fromCharCode(65 + oi)}</span>
									<div class="ask-opt-body">
										<span class="ask-opt-title">{opt.title}</span>
										{#if opt.subtitle}<span class="ask-opt-sub">{opt.subtitle}</span>{/if}
									</div>
								</button>
							{/each}
						</div>
					{/if}
					{#if q.chips?.length}
						<div class="chips">
							{#each q.chips as chip (chip)}
								<button class="chip" disabled={flow.busy} onclick={() => void flow.answer({ text: chip })}>
									{chip}
								</button>
							{/each}
						</div>
					{/if}
					{#if q.step === "offer"}<OfferCard {flow} oncancel={onclose} />{/if}
				</div>
			</div>
		{/if}
	</div>

	{#if q?.input}
		<div class="composer">
			{#if flow.inputError}<p class="error" role="alert">{flow.inputError}</p>{/if}
			<div class="box">
				<textarea
					bind:this={box}
					rows="1"
					maxlength={q.input.max}
					placeholder={q.input.placeholder}
					aria-label={q.text}
					aria-invalid={flow.inputError ? "true" : undefined}
					bind:value={flow.input}
					oninput={() => (flow.inputError = "")}
					onkeydown={key}></textarea>
				<span class="count" class:over={charCount(flow.input) > q.input.max}>
					{m.crew_recruit_counter({ count: charCount(flow.input), max: q.input.max })}
				</span>
				<button
					class="send"
					aria-label={m.crew_recruit_action_send()}
					disabled={flow.busy || !flow.input.trim()}
					onclick={send}
				>
					<ArrowUp size={16} />
				</button>
			</div>
		</div>
	{/if}
</section>

<style>
	.recruit {
		display: flex;
		flex-direction: column;
		height: 100%;
		min-height: 0;
	}
	.top {
		display: flex;
		align-items: center;
		gap: 16px;
		padding: 20px clamp(24px, 5%, 64px) 4px;
	}
	.stage {
		flex: none;
		width: 132px;
		height: 132px;
		display: flex;
		align-items: center;
		justify-content: center;
	}
	h2 {
		flex: 1;
		margin: 0;
		font-size: 18px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.typing {
		padding: 4px 0;
	}
	.setup-ask {
		margin-top: 8px;
	}
	.chips {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
		margin-top: 10px;
	}
	.chip {
		padding: 6px 16px;
		border-radius: 999px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
		font-size: 14px;
		cursor: pointer;
	}
	.chip:hover:not(:disabled) {
		background: color-mix(in oklab, var(--crew) 12%, var(--ca-surface-sunken));
		border-color: color-mix(in oklab, var(--crew) 40%, transparent);
	}
	.chip:disabled {
		opacity: 0.5;
	}
	.chip:focus-visible,
	.send:focus-visible,
	textarea:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.composer {
		padding: 8px clamp(24px, 5%, 64px) 20px;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.box {
		display: flex;
		align-items: flex-end;
		gap: 8px;
		padding: 8px 10px 8px 14px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 20px;
		background: var(--ca-surface-sunken);
	}
	textarea {
		flex: 1;
		resize: none;
		border: 0;
		background: none;
		font: inherit;
		font-size: 14px;
		color: var(--ca-text-primary);
		max-height: 160px;
		field-sizing: content;
	}
	.count {
		font-size: 11px;
		color: var(--ca-text-secondary);
		align-self: center;
	}
	.count.over {
		color: var(--ca-danger, #e5484d);
	}
	.send {
		width: 30px;
		height: 30px;
		border-radius: 50%;
		border: 0;
		background: var(--crew);
		color: var(--ca-text-on-brand);
		display: flex;
		align-items: center;
		justify-content: center;
		cursor: pointer;
	}
	.send:disabled {
		opacity: 0.4;
	}
	.error {
		margin: 0 8px;
		font-size: 12px;
		color: var(--ca-danger, #e5484d);
	}
</style>
