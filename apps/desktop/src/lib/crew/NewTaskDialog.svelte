<script lang="ts">
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { discardGuard } from "#lib/discardGuard.ts";
	/**
	 * NewTaskDialog: a task for a crewmate, started from the palette with nobody chosen. The recipient defaults to the first
	 * mate (the one that takes what names no crewmate) and is shown; it can be changed. Mounted by the workspace while open.
	 */
	import { Button, Dialog, Select, TextArea, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { crewmateKey } from "#lib/crew/crewmateKey.ts";
	import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { open, onclose }: { open: boolean; onclose: () => void } = $props();

	const all = $derived(crew.activeCrewmates);
	const hero = $derived(firstMate.hero);
	let picked = $state("");
	// The first mate until the person chooses another (and again whenever it changes while nothing was chosen).
	const to = $derived(
		all.find((e) => crewmateKey(e.hostKey, e.crewmate.id) === picked) ??
			hero ??
			(all.length === 1 ? all[0] : null),
	);
	let prompt = $state("");
	let busy = $state(false);

	const options = $derived(
		all.map((e) => ({
			value: crewmateKey(e.hostKey, e.crewmate.id),
			label: firstMate.is(e.hostKey, e.crewmate.id)
				? m.crew_first_mate_option_first({ name: e.crewmate.name })
				: e.crewmate.name,
		})),
	);

	const dismiss = discardGuard(
		() => !!prompt.trim(),
		(v) => {
			if (v) return;
			prompt = "";
			onclose();
		},
	);

	async function send() {
		const text = prompt.trim();
		if (!to || !text || busy) return;
		busy = true;
		try {
			await crew.sendTask(text, [], false, false, { hostKey: to.hostKey, crewmateId: to.crewmate.id });
			marked({ crewmate: to.crewmate }).info(m.crew_first_mate_new_task_sent({ name: to.crewmate.name }));
			onclose();
			prompt = "";
			void crewNav.openChat(to.hostKey, to.crewmate.id);
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}
</script>

<Dialog bind:open={() => open, dismiss.set} title={m.crew_first_mate_new_task_title()} size="md">
	<div class="form">
		<Select
			label={m.crew_first_mate_new_task_to()}
			placeholder={m.crew_first_mate_new_task_choose()}
			value={to ? crewmateKey(to.hostKey, to.crewmate.id) : ""}
			onchange={(v) => (picked = v)}
			{options}
		/>
		<TextArea
			label={m.crew_first_mate_new_task_prompt()}
			placeholder={m.crew_first_mate_new_task_placeholder()}
			bind:value={prompt}
			rows={6}
			autofocus
			onkeydown={(e) => {
				if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
					e.preventDefault();
					void send();
				}
			}}
		/>
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={onclose}>{m.common_action_cancel()}</Button>
		<Button disabled={!to || !prompt.trim() || busy} onclick={() => void send()}>
			{m.crew_first_mate_new_task_send()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
</style>
