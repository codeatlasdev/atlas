<script lang="ts">
	import SearchField from "#lib/components/SearchField.svelte";
	/**
	 * RecruitPanel — hiring a crewmate as a short chat, drawn like any other: its face beside what it says, asleep until
	 * it can think and dressing up as you answer, and chips in the header that fill with name, job and project. It ends in an offer card; nothing exists on the crew server until Recruit. Cancel creates nothing and
	 * asks first; leaving keeps the conversation for the next time.
	 * The crew workspace mounts it for `crewNav.panel` of kind recruit.
	 */
	import { tick, untrack } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { Briefcase, CircleAlert, Dices, FolderGit2, RotateCw, UserRound } from "@lucide/svelte";
	import Column from "#lib/chat/Column.svelte";
	import Composer from "#lib/chat/Composer.svelte";
	import { saveDraft } from "#lib/chat/draft.ts";
	import LiveRow from "#lib/chat/LiveRow.svelte";
	import MessageText from "#lib/chat/MessageText.svelte";
	import QuestionCard from "#lib/chat/QuestionCard.svelte";
	import SentMessage from "#lib/chat/SentMessage.svelte";
	import Speaker from "#lib/chat/Speaker.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { projectLabel, type RecruitStep } from "#lib/crew/crewSetup.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { optionIn } from "#lib/crew/motion.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { RecruitFlow, type RecruitSeed } from "./recruit.svelte.ts";

	let { seed, onclose }: { seed: RecruitSeed; onclose: () => void } = $props();

	// A conversation with answers is taken up again, and so are words typed to the same server and not sent; otherwise
	// a new seed (another click on a Recruit button while this is open) starts over.
	const flow = $derived.by(() => {
		const s = seed;
		return untrack(() => {
			const kept = crewNav.recruiting;
			// Never another project's: its crewmate would be made there.
			const same = !s.project || s.project.path === kept?.projectPath;
			if (kept?.held && same && (kept.resumable || !s.hostKey || s.hostKey === kept.hostKey)) return kept;
			return (crewNav.recruiting = new RecruitFlow(
				s,
				ws.doc.worktrees.map((w) => ({ name: w.name, path: w.path, branch: w.branch || undefined })),
			));
		});
	});

	async function cancel() {
		const f = flow;
		if (
			f.resumable &&
			!(await confirmDialog(m.workbench_ask_discard_title(), {
				confirmLabel: m.capture_discard(),
				destructive: true,
			}))
		)
			return;
		saveDraft(draftKey, { text: "", images: [] });
		f.dispose();
		onclose();
	}

	$effect(() => {
		const f = flow;
		f.shown = true;
		if (untrack(() => f.held)) return () => (f.shown = false);
		// init reads the store (the server, its engines): that must not make this effect run again when the crew list
		// refreshes (after Recruit it did, and the cleanup below stopped the chat from opening).
		void untrack(() => f.init()).then(() => {
			// No server engine is ready: sign one in on that server.
			if (f.noEngine) {
				const server = f.hostKey;
				onclose();
				crewOnboarding.openAt("engine", null, server);
			}
		});
		return () => {
			f.shown = false;
			if (!f.held) f.dispose();
		};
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
	const faceState = $derived(
		flow.waking ? "offline" : flow.hello ? "needs_you" : flow.typing || flow.busy ? "working" : "idle",
	);

	// The nameplate: what the conversation has settled so far. A project the person turned down reads as such once asked.
	const ORDER: RecruitStep[] = ["role", "project", "name", "look", "offer"];
	const past = (s: RecruitStep) => ORDER.indexOf(flow.step) > ORDER.indexOf(s);
	const plate = $derived([
		{ id: "name", Icon: UserRound, field: m.crew_recruit_field_name(), value: flow.draft.name },
		{ id: "role", Icon: Briefcase, field: m.crew_recruit_field_role(), value: flow.draft.role },
		{
			id: "project",
			Icon: FolderGit2,
			field: m.crew_recruit_field_project(),
			value: flow.draft.project
				? projectLabel(flow.draft.project)
				: past("project")
					? m.crew_recruit_project_none()
					: "",
		},
	]);

	// The look step: a radiogroup of big faces; the arrow keys move between them (the focused one is tried on).
	let lookEls = $state<HTMLButtonElement[]>([]);
	let lookFocus = $state(0);
	function lookKey(e: KeyboardEvent, i: number, n: number) {
		const to =
			e.key === "ArrowRight" || e.key === "ArrowDown"
				? (i + 1) % n
				: e.key === "ArrowLeft" || e.key === "ArrowUp"
					? (i + n - 1) % n
					: -1;
		if (to < 0) return;
		e.preventDefault();
		lookEls[to]?.focus();
	}

	let thread = $state<ReturnType<typeof Column>>();
	let box = $state<ReturnType<typeof Composer>>();
	const toEnd = () => thread?.toEnd();
	$effect(() => {
		void [flow.focusInput, flow.question];
		void tick().then(() => box?.focus());
	});
	$effect(() => {
		if (q?.step === "look") lookFocus = 0;
	});

	/** The box's draft: of this question, so an answer given by a press leaves no words for the next. */
	const draftKey = $derived(`recruit:${flow.faceSeed}:${q?.step}`);
	/** Refused, the words stay in the box. */
	async function send(text: string) {
		const f = flow;
		await f.answer({ text });
		if (f.inputError) throw new Error(f.inputError);
	}

	/** What the crewmate said last and has no answer to yet: it stands with its face, under it. */
	const answered = $derived(flow.messages.findLastIndex((x) => x.kind === "user") + 1);
	const ask = $derived(
		q && q.step !== "offer"
			? {
					question: q.text,
					options:
						q.step === "look"
							? []
							: shownOptions.map((o) => ({
									key: o.id,
									title: o.title,
									...(o.subtitle ? { detail: o.subtitle } : {}),
								})),
				}
			: undefined,
	);
</script>

<section
	class="recruit"
	aria-label={m.crew_recruit_title()}
	data-chat
	tabindex="-1"
	style:--crew={flow.faceLook.color}
	style:--chat-accent={flow.faceLook.color}
>
	<header>
		<h2>{m.crew_recruit_title()}</h2>
		<!-- The offer card says all of it again, editable: the plate gives way to it instead of repeating it. -->
		{#if !flow.waking && flow.step !== "offer"}
			<ul class="plate" aria-label={m.crew_recruit_plate_label()}>
				{#each plate.filter((chip) => chip.value) as { id, Icon, field, value } (id)}
					<li class="plate-chip {id}" title={value}>
						<span class="sr">{m.crew_recruit_plate_item({ field, value })}</span>
						<span class="plate-icon" aria-hidden="true"><Icon size={12} /></span>
						<span class="plate-value" aria-hidden="true">{value}</span>
					</li>
				{/each}
			</ul>
		{/if}
		<div class="cancel">
			<Button variant="ghost" size="sm" onclick={cancel} disabled={flow.step === "offer" && flow.busy}>
				{m.common_action_cancel()}
			</Button>
		</div>
	</header>

	<Column
		bind:this={thread}
		start={!flow.messages.length}
		watch={() => [flow.messages.length, flow.question, flow.typing, flow.step, flow.error]}
	>
		{#each flow.messages.slice(0, answered) as msg, i (i)}
			{#if msg.kind === "user"}
				<SentMessage sent={{ text: msg.text }} open ontoggle={() => {}} />
			{:else}
				{#if flow.messages[i - 1]?.kind !== "crewmate"}
					<Speaker name={flow.draft.name || m.crew_recruit_title()}>
						{#snippet face()}<CrewmateFace
								seed={flow.faceSeed}
								look={flow.faceLook}
								state="idle"
								size={22}
							/>{/snippet}
					</Speaker>
				{/if}
				<MessageText text={msg.text} />
			{/if}
		{/each}

		<!-- One face from the first word to the last: it nods, dresses and cheers as the answers land. -->
		<div class="now">
			<Speaker name={flow.draft.name || m.crew_recruit_title()}>
				{#snippet face()}<CrewmateFace
						seed={flow.faceSeed}
						look={flow.faceLook}
						state={faceState}
						size={40}
						track
						react={flow.react}
						ack={flow.nod}
						cheer={flow.cheer}
					/>{/snippet}
			</Speaker>
		</div>
		{#each flow.messages.slice(answered) as msg, i (i)}
			<MessageText text={msg.text} />
		{/each}

		{#if flow.waking}
			<div role="status">
				<LiveRow live={{ kind: "writing" }} text={m.crew_recruit_waking()} />
			</div>
		{:else if flow.typing}
			<LiveRow live={{ kind: "writing" }} text={m.crew_chat_setup_conversation_thinking()} />
		{/if}

		{#if flow.unreachable}
			<div role="alert">
				<MessageText
					text={flow.hostKey ? m.crew_recruit_unreachable({ server: flow.serverName }) : flow.unreachable}
				/>
			</div>
			{#if flow.hostKey}
				<details>
					<summary>{m.common_details()}</summary>
					<span class="ca-selectable">{flow.unreachable}</span>
				</details>
			{/if}
			<div>
				<Button size="sm" variant="outlined" loading={flow.retrying} onclick={() => void flow.retry()}>
					{#snippet leading()}<RotateCw size={14} />{/snippet}
					{m.common_action_retry()}
				</Button>
			</div>
		{/if}

		{#if ask}
			<div class="ask" class:long={filterable}>
				<QuestionCard
					{ask}
					letters
					onpick={flow.busy ? undefined : (option) => void flow.answer({ option })}
					lead={filterable ? narrow : undefined}
					actions={q?.looks?.length || q?.chips?.length ? more : undefined}
				/>
			</div>
		{:else if q}
			<MessageText text={q.text} />
			<Lazy load={() => import("./OfferCard.svelte")} props={{ flow, oncancel: cancel, onshown: toEnd }} />
		{/if}

		{#snippet foot()}
			{#if q?.input}
				<Composer
					bind:this={box}
					{draftKey}
					plain
					max={q.input.max}
					invalid={!!flow.inputError}
					placeholder={q.input.placeholder}
					blocked={flow.busy ? { title: "", held: true } : undefined}
					oninput={() => (flow.inputError = "")}
					ondraft={(draft) => (flow.input = draft.text)}
					onsend={send}
					above={flow.inputError ? refused : undefined}
				/>
			{/if}
		{/snippet}
	</Column>
</section>

{#snippet narrow()}
	<SearchField
		placeholder={m.crew_recruit_filter_projects()}
		aria-label={m.crew_recruit_filter_projects()}
		bind:value={filter}
	/>
	{#if noMatch}<p class="hint">{m.crew_recruit_filter_no_match()}</p>{/if}
{/snippet}

{#snippet more()}
	{#if q?.step === "look" && q.looks?.length}
		{@const n = q.looks.length}
		<div
			class="looks"
			role="radiogroup"
			aria-label={q.text}
			tabindex="-1"
			onpointerleave={() => flow.tryLook(null)}
		>
			{#each q.looks as look, li (li)}
				<button
					class="look"
					role="radio"
					aria-checked="false"
					aria-label={q.options?.[li]?.title}
					tabindex={li === lookFocus ? 0 : -1}
					style:--look={look.color}
					bind:this={lookEls[li]}
					in:optionIn={{ index: li }}
					disabled={flow.busy}
					onpointerenter={() => flow.tryLook(li)}
					onfocus={() => {
						lookFocus = li;
						flow.tryLook(li);
					}}
					onblur={() => flow.tryLook(null)}
					onkeydown={(e) => lookKey(e, li, n)}
					onclick={() => void flow.answer({ option: `look:${li}` })}
				>
					<CrewmateFace seed={`${flow.faceSeed}:look:${li}`} {look} state="idle" size={64} />
				</button>
			{/each}
			<button class="chip more" disabled={flow.busy} onclick={() => flow.shuffleLooks()}>
				<Dices size={14} aria-hidden="true" />
				{m.crew_recruit_look_shuffle()}
			</button>
		</div>
	{/if}
	{#if q?.chips?.length}
		<div class="chips">
			{#each q.chips as chip, ci (chip)}
				<button
					class="chip"
					in:optionIn={{ index: ci }}
					disabled={flow.busy}
					onclick={() => void flow.answer({ text: chip })}
				>
					<CrewmateFace seed={chip} state="idle" size={20} />
					<span>{chip}</span>
				</button>
			{/each}
			{#if q.step === "name"}
				<button class="chip more" disabled={flow.busy} onclick={() => flow.moreNames()}>
					<Dices size={14} aria-hidden="true" />
					{m.crew_recruit_more_names()}
				</button>
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet refused()}
	<p class="error" role="alert">
		<CircleAlert size={14} aria-hidden="true" />
		<span>{flow.inputError}</span>
		{#if flow.needsGithub}
			<Button size="sm" variant="ghost" onclick={() => (githubCrew.openIntegrations = true)}>
				{m.crew_recruit_connect_github()}
			</Button>
		{/if}
	</p>
{/snippet}

<style>
	.recruit {
		display: flex;
		flex: 1;
		flex-direction: column;
		height: 100%;
		min-height: 0;
		outline: none;
	}
	header {
		display: flex;
		flex-wrap: wrap;
		flex: none;
		align-items: center;
		gap: 8px 12px;
		min-height: 40px;
		padding: var(--title-pad, 0px) 12px 0;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	h2 {
		margin: 0;
		font-size: 14px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.cancel {
		margin-left: auto;
	}
	.plate {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		min-width: 0;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.plate-chip {
		position: relative;
		display: inline-flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
		max-width: 200px;
		padding: 2px 8px;
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 999px;
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.plate-icon {
		/* On the middle of the letters beside it (#1531). */
		translate: 0 0.5px;
		display: inline-flex;
		flex: none;
	}
	.plate-value {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		margin: -1px;
		overflow: hidden;
		clip-path: inset(50%);
		white-space: nowrap;
	}
	.now {
		margin-top: 8px;
	}
	details {
		font-size: 12.5px;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.ask {
		display: flex;
		flex-direction: column;
	}
	.ask.long :global([data-card] ol) {
		max-height: 320px;
		overflow-y: auto;
	}
	.hint {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.looks,
	.chips {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	.look {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		padding: 6px;
		border: 0.5px solid color-mix(in oklab, var(--look) 40%, var(--ca-outline-subtle));
		border-radius: 14px;
		background: var(--ca-surface-base);
		cursor: default;
	}
	.look:hover:not(:disabled) {
		border-color: var(--look);
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		height: 28px;
		padding: 0 10px 0 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 999px;
		background: var(--ca-surface-base);
		font: inherit;
		font-size: 13px;
		color: var(--ca-text-primary);
		cursor: default;
	}
	.chip:hover:not(:disabled) {
		background: var(--ca-vibrancy-fill);
	}
	.chip.more {
		padding-left: 10px;
		color: var(--ca-text-secondary);
	}
	.look:disabled,
	.chip:disabled {
		opacity: 0.5;
	}
	.look:focus-visible,
	.chip:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 2px;
	}
	.error {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 0;
		padding: 0 12px;
		font-size: 12.5px;
		color: color-mix(in oklab, var(--ca-semantic-error) 85%, var(--ca-text-primary));
	}
	.error :global(svg) {
		flex: none;
	}
</style>
