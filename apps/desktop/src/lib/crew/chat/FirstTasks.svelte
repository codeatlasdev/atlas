<script lang="ts">
	/**
	 * FirstTasks — what a crewmate with no conversation yet says: its hello as its own bubble (name, job) and, under it,
	 * the ways to start as a lettered card like the ones agents ask with. Picking a letter sends that text as the first
	 * task through the composer's own send path. The message box is not on screen while the card is (a choice is not a
	 * place to type): "Other…" brings it, with the cursor in it, and sends nothing. The
	 * thread shows this only while the crewmate has no task and nothing on its way, so it never comes back. A, B, C
	 * (and the letter of "Other…") work from the keyboard while no field has the focus and the box is empty.
	 */
	import { msgIn } from "#lib/crew/motion.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { Crewmate } from "#lib/crew.ts";
	import { projectName } from "#lib/crew/projectRef.ts";
	import { startersFor } from "./starters.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	interface Props {
		crewmate: Crewmate;
		chat: ChatState;
	}

	let { crewmate, chat }: Props = $props();

	const starters = $derived(startersFor(crewmate.role, projectName(crewmate.project)));
	const letter = (i: number) => String.fromCharCode(65 + i);

	function pick(text: string) {
		// The card goes away once the message is on the thread; a second click before then must not send it again.
		if (chat.pending.length > 0) return;
		void chat.sendNow(text);
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || e.key.length !== 1) return;
		const i = e.key.toUpperCase().charCodeAt(0) - 65;
		if (i < 0 || i > starters.length) return;
		const at = e.target as HTMLElement | null;
		// Only where a letter is not text or a menu's type-ahead: the page itself, or the chat with nothing typed in it.
		if (at && at !== document.body && !at.closest(".chat-col")) return;
		if (at?.closest("input, textarea, select, [contenteditable]")) return;
		if (chat.prompt.trim()) return;
		e.preventDefault();
		if (i === starters.length) void chat.write();
		else pick(starters[i]);
	}
</script>

<svelte:window {onkeydown} />

<!-- A chat with nothing in it yet: who is here, in their own face. -->
<div class="meet" aria-hidden="true">
	<CrewmateFace seed={crewmate.id} look={crewmate.look} state="idle" size={88} track />
</div>
<div class="msg-in group-start first-tasks" in:msgIn>
	<span class="avatar">
		<CrewmateFace seed={crewmate.id} look={crewmate.look} state="idle" size={22} track />
	</span>
	<div class="msg-in-body">
		<div class="bubble in">
			<p class="hello">{m.crew_conv_hello({ name: crewmate.name })}</p>
			{#if crewmate.role.trim()}<p>{m.crew_conv_my_job({ role: crewmate.role.trim() })}</p>{/if}
			<p>{m.crew_conv_intro()}</p>
		</div>
		<div class="ask-card" role="group" aria-label={m.crew_conv_starters_label()}>
			{#each starters as text, i (text)}
				<button class="ask-option starter" onclick={() => pick(text)}>
					<span class="ask-key">{letter(i)}</span>
					<div class="ask-opt-body"><span class="ask-opt-title">{text}</span></div>
				</button>
			{/each}
			<button class="ask-option" onclick={() => void chat.write()}>
				<span class="ask-key">{letter(starters.length)}</span>
				<div class="ask-opt-body"><span class="ask-opt-title">{m.crew_chat_choice_other()}</span></div>
			</button>
		</div>
	</div>
</div>

<style>
	.meet {
		display: flex;
		justify-content: center;
		padding: 16px 0 8px;
	}
	.first-tasks {
		margin: auto 0;
		padding-top: 40px;
		padding-bottom: 40px;
	}
	/* The bubble keeps the text's own line breaks (chat.css): here the lines are paragraphs, not the template's. */
	.bubble {
		white-space: normal;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.bubble p {
		margin: 0;
	}
	.bubble .hello {
		font-weight: 600;
	}
</style>
