<script lang="ts">
	/**
	 * RecruitPanel — hiring a crewmate as a short chat with the big living face, which dresses up as you answer. It
	 * ends in an offer card; nothing exists on the crew server until Recruit. Cancel (or leaving) creates nothing.
	 * The crew workspace mounts it for `crewNav.panel` of kind recruit.
	 */
	import { tick, untrack } from "svelte";
	import { Button, Spinner } from "@codeatlasdev/ui";
	import { ArrowUp, CircleAlert, Dices, RotateCw } from "@lucide/svelte";
	import CrewTyping from "#lib/crew/CrewTyping.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { charCount } from "#lib/crew/crewSetup.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { msgIn, msgOut, optionIn } from "#lib/crew/motion.ts";
	import "#lib/crew/chat/chat.css";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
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
		// init reads the store (the server, its engines): that must not make this effect run again when the crew list
		// refreshes (after Recruit it did, and the cleanup below stopped the chat from opening).
		void untrack(() => f.init()).then(() => {
			// No server engine is ready: the onboarding sets one up instead.
			if (f.noEngine) {
				onclose();
				replayCrewOnboarding();
			}
		});
		return () => f.dispose();
	});

	const q = $derived(flow.question);

	// The sidebar reads a failed server again by itself; when it answers, the conversation waiting on it goes on.
	const serverUp = $derived(crew.servers.find((h) => h.key === flow.hostKey)?.ok === true);
	$effect(() => {
		if (serverUp && untrack(() => flow.unreachable && !flow.retrying)) void untrack(() => flow.retry());
	});

	// The project question lists every open project and every repository of the server: a filter finds one.
	let filter = $state("");
	$effect(() => {
		void q?.step;
		filter = "";
	});
	const filterable = $derived(q?.step === "project" && (q.options?.length ?? 0) > 6);
	const shownOptions = $derived(
		(q?.options ?? []).filter((o) => {
			const f = filter.trim().toLowerCase();
			if (!filterable || !f || o.write || o.id === "none") return true;
			return `${o.title} ${o.subtitle ?? ""}`.toLowerCase().includes(f);
		}),
	);
	const noMatch = $derived(
		filterable && filter.trim() !== "" && shownOptions.every((o) => o.write || o.id === "none"),
	);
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

		{#if flow.unreachable}
			<div class="msg-in" in:msgIn>
				<div class="msg-in-body">
					<div class="bubble in" role="alert">
						{m.crew_recruit_unreachable({ server: flow.serverName, reason: flow.unreachable })}
					</div>
					<div class="retry">
						<Button size="sm" variant="outlined" loading={flow.retrying} onclick={() => void flow.retry()}>
							{#snippet leading()}<RotateCw size={14} />{/snippet}
							{m.common_action_retry()}
						</Button>
					</div>
				</div>
			</div>
		{/if}

		{#if q}
			<div class="msg-in" in:msgIn>
				<div class="msg-in-body">
					<div class="bubble in">{q.text}</div>
					{#if filterable}
						<input
							class="filter"
							type="search"
							placeholder={m.crew_recruit_filter_projects()}
							aria-label={m.crew_recruit_filter_projects()}
							bind:value={filter}
						/>
						{#if noMatch}<p class="hint">{m.crew_recruit_filter_no_match()}</p>{/if}
					{/if}
					{#if q.options}
						<div class="ask-card setup-ask" class:scroll={filterable}>
							{#each shownOptions as opt, oi (opt.id)}
								<button
									class="ask-option"
									in:optionIn={{ index: oi }}
									disabled={flow.busy}
									onclick={() => void flow.answer({ option: opt.id })}
								>
									<span class="ask-key">{oi < 26 ? String.fromCharCode(65 + oi) : ""}</span>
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
							{#each q.chips as chip, ci (chip)}
								<button
									class="chip"
									in:optionIn={{ index: ci }}
									disabled={flow.busy}
									onclick={() => void flow.answer({ text: chip })}
								>
									<CrewmateFace seed={chip} state="idle" size={22} />
									<span>{chip}</span>
								</button>
							{/each}
							{#if q.step === "name"}
								<button class="chip more" disabled={flow.busy} onclick={() => flow.moreNames()}>
									<span class="dice" aria-hidden="true"><Dices size={16} /></span>
									<span>{m.crew_recruit_more_names()}</span>
								</button>
							{/if}
						</div>
					{/if}
					{#if q.step === "offer"}<OfferCard {flow} oncancel={onclose} />{/if}
				</div>
			</div>
		{/if}
	</div>

	{#if q?.input}
		{@const used = charCount(flow.input)}
		<div class="composer">
			<!-- One box like the chat's: focus and errors show on the box itself, never as a ring around the text. -->
			<div class="box" class:invalid={!!flow.inputError} class:busy={flow.busy}>
				<textarea
					bind:this={box}
					rows="1"
					maxlength={q.input.max}
					placeholder={q.input.placeholder}
					aria-label={q.text}
					aria-invalid={flow.inputError ? "true" : undefined}
					aria-describedby={flow.inputError ? "recruit-input-error" : undefined}
					bind:value={flow.input}
					oninput={() => (flow.inputError = "")}
					onkeydown={key}></textarea>
				<!-- The count only near the limit: a "0/200" on every question is noise. -->
				{#if used >= q.input.max * 0.8}
					<span class="count" class:over={used > q.input.max}>
						{m.crew_recruit_counter({ count: used, max: q.input.max })}
					</span>
				{/if}
				<button
					class="send"
					aria-label={m.crew_recruit_action_send()}
					aria-busy={flow.busy}
					disabled={flow.busy || !flow.input.trim()}
					onclick={send}
				>
					{#if flow.busy}<Spinner size={16} />{:else}<ArrowUp size={18} />{/if}
				</button>
			</div>
			{#if flow.inputError}
				<p class="error" id="recruit-input-error" role="alert" in:msgIn>
					<CircleAlert size={14} aria-hidden="true" />
					<span>{flow.inputError}</span>
					{#if flow.needsGithub}
						<Button size="sm" variant="ghost" onclick={() => (githubCrew.openIntegrations = true)}>
							{m.crew_recruit_connect_github()}
						</Button>
					{/if}
				</p>
			{/if}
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
	.setup-ask.scroll {
		max-height: 320px;
		overflow-y: auto;
	}
	.retry {
		margin-top: 8px;
	}
	.filter {
		margin-top: 8px;
		width: 100%;
		max-width: 420px;
		box-sizing: border-box;
		font: inherit;
		font-size: 14px;
		padding: 6px 12px;
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
	}
	.filter:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.hint {
		margin: 6px 0 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.chips {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
		margin-top: 10px;
	}
	/* A name chip is a crewmate you could have: its face, the name, and it leans in when pointed at. */
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		padding: 4px 14px 4px 5px;
		border-radius: 999px;
		border: 1px solid color-mix(in oklab, var(--crew) 22%, var(--ca-outline-subtle));
		background: color-mix(in oklab, var(--crew) 6%, var(--ca-surface-raised));
		color: var(--ca-text-primary);
		font-size: 14px;
		font-weight: 500;
		cursor: pointer;
		transition:
			transform 140ms var(--ca-ease-out, ease-out),
			background-color 140ms,
			border-color 140ms,
			box-shadow 140ms;
	}
	.chip:hover:not(:disabled) {
		transform: translateY(-1px);
		background: color-mix(in oklab, var(--crew) 16%, var(--ca-surface-raised));
		border-color: color-mix(in oklab, var(--crew) 55%, transparent);
		box-shadow: 0 4px 14px -6px color-mix(in oklab, var(--crew) 60%, transparent);
	}
	.chip:active:not(:disabled) {
		transform: translateY(0) scale(0.97);
	}
	.chip.more {
		padding-left: 10px;
		border-style: dashed;
		background: transparent;
		color: var(--ca-text-secondary);
	}
	.chip.more:hover:not(:disabled) {
		color: var(--ca-text-primary);
	}
	.dice {
		display: inline-flex;
		transition: transform 300ms var(--ca-ease-out, ease-out);
	}
	.chip.more:hover:not(:disabled) .dice {
		transform: rotate(-35deg);
	}
	@media (prefers-reduced-motion: reduce) {
		.chip,
		.chip:hover:not(:disabled),
		.chip:active:not(:disabled),
		.dice,
		.chip.more:hover:not(:disabled) .dice {
			transition: none;
			transform: none;
		}
	}
	.chip:disabled {
		opacity: 0.5;
	}
	.chip:focus-visible,
	.send:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.composer {
		padding: 8px clamp(24px, 5%, 64px) 20px;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	/* The chat composer's box (crew/chat/Composer.svelte): raised pill, the border takes the crewmate's colour on focus with
	   a soft halo, the error colour when the answer was refused. */
	.box {
		--ring: var(--crew, var(--ca-brand-main));
		display: flex;
		align-items: flex-end;
		gap: 6px;
		min-height: 52px;
		padding: 8px 8px 8px 18px;
		border-radius: 26px;
		border: 1px solid color-mix(in oklab, var(--ca-text-primary) 12%, transparent);
		background: color-mix(in oklab, var(--ca-text-primary) 6%, var(--ca-surface-raised, var(--ca-surface)));
		transition:
			border-color 140ms ease,
			box-shadow 180ms ease;
	}
	.box:focus-within {
		border-color: color-mix(in oklab, var(--ring) 65%, transparent);
		box-shadow: 0 0 0 4px color-mix(in oklab, var(--ring) 16%, transparent);
	}
	.box.invalid {
		--ring: var(--ca-semantic-error, #ef4444);
		border-color: color-mix(in oklab, var(--ring) 65%, transparent);
	}
	.box.busy {
		opacity: 0.85;
	}
	textarea {
		flex: 1;
		min-width: 0;
		align-self: center;
		resize: none;
		border: 0;
		outline: none;
		background: none;
		font: inherit;
		font-size: 15px;
		line-height: 1.5;
		padding: 6px 0;
		color: var(--ca-text-primary);
		max-height: 192px;
		field-sizing: content;
	}
	textarea::placeholder {
		color: var(--ca-text-secondary);
	}
	.count {
		font-size: 11px;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-secondary);
		align-self: center;
	}
	.count.over {
		color: var(--ca-semantic-error, #ef4444);
	}
	.send {
		flex: none;
		width: 36px;
		height: 36px;
		border-radius: 50%;
		border: 0;
		background: var(--crew, var(--ca-brand-main));
		color: var(--ca-text-on-brand);
		display: flex;
		align-items: center;
		justify-content: center;
		cursor: default;
		transition:
			opacity 120ms ease,
			transform 120ms ease;
	}
	.send:not(:disabled):active {
		transform: scale(0.94);
	}
	.send:disabled {
		opacity: 0.35;
	}
	.error {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 0 18px;
		font-size: 12.5px;
		line-height: 1.4;
		color: color-mix(in oklab, var(--ca-semantic-error, #ef4444) 85%, var(--ca-text-primary));
	}
	.error :global(svg) {
		flex: none;
	}
	@media (prefers-reduced-motion: reduce) {
		.box,
		.send {
			transition: none;
		}
	}
</style>
