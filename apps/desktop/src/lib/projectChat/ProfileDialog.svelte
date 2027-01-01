<!--
	What makes an agent the person's own: a name, a face and how it should work. From here it can also go on by itself, as
	a crewmate that knows this conversation.
-->
<script lang="ts">
	import { Button, Dialog, TextArea, TextField } from "@codeatlasdev/ui";
	import { untrack } from "svelte";
	import { errText } from "#lib/api.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { normalizeLook, type CrewmateLook } from "#lib/crew/look.ts";
	import { discardGuard } from "#lib/discardGuard.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { Conversation } from "./conversation.ts";

	let { conversation, onclose }: { conversation: Conversation; onclose: () => void } = $props();

	const was = untrack(() => conversation.profile);
	const seed = untrack(() => conversation.id);
	let open = $state(true);
	let name = $state(was.name ?? "");
	let instructions = $state(was.instructions ?? "");
	let look = $state.raw<CrewmateLook | undefined>(was.look ? normalizeLook(was.look, seed) : undefined);
	const face = $derived(look ?? normalizeLook(undefined, seed));
	let dressing = $state(false);
	let busy = $state(false);
	let error = $state("");

	const changed = $derived(
		name.trim() !== (was.name ?? "") ||
			instructions.trim() !== (was.instructions ?? "") ||
			(look !== undefined && JSON.stringify(look) !== JSON.stringify(was.look)),
	);
	const dismiss = discardGuard(
		() => changed && !busy,
		(to) => {
			open = to;
			if (!to) onclose();
		},
	);

	async function run(work: () => Promise<void>) {
		busy = true;
		error = "";
		try {
			await work();
			open = false;
			onclose();
		} catch (e) {
			error = errText(e);
		} finally {
			busy = false;
		}
	}
	const keep = () =>
		conversation.setProfile({
			name: name.trim(),
			instructions: instructions.trim(),
			...(look ? { look } : {}),
		});
	const save = () => run(keep);
	const promote = () =>
		run(async () => {
			if (changed) await keep();
			// The press asks for crewmates here, as Recruit's does: nothing new when this computer has them already.
			await hostCall("crew_host_start", {});
			const args = { conversation: conversation.id, name: name.trim(), look: face };
			const { crewmate } = await hostCall<{ crewmate: { id: string } }>("chat_to_crewmate", args);
			await crew.refreshHost("");
			await crewNav.openChat("", crewmate.id);
		});
</script>

<Dialog bind:open={() => open, dismiss.set} title={m.project_chat_profile_title()} size="sm">
	<form
		class="profile"
		onsubmit={(e) => {
			e.preventDefault();
			if (changed && !busy) void save();
		}}
	>
		<div class="who">
			<button
				type="button"
				class="face"
				aria-label={m.crew_workspace_crewmate_editor_customize_look()}
				onclick={() => (dressing = true)}
			>
				<CrewmateFace {seed} look={face} state="idle" size={64} />
			</button>
			<TextField label={m.project_chat_profile_name()} bind:value={name} maxlength={40} autocomplete="off" />
		</div>
		<TextArea
			label={m.project_chat_profile_instructions()}
			placeholder={m.project_chat_profile_instructions_hint()}
			bind:value={instructions}
			rows={5}
		/>
		<div class="alone">
			<p>
				{m.project_chat_profile_crewmate_about()}
				{#if !name.trim()}<b>{m.project_chat_profile_name_first()}</b>{/if}
			</p>
			<Button size="sm" variant="outlined" disabled={busy || !name.trim()} onclick={() => void promote()}>
				{m.project_chat_profile_crewmate()}
			</Button>
		</div>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
	</form>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => ((open = false), onclose())}>{m.common_action_cancel()}</Button>
		<Button disabled={!changed || busy} onclick={() => void save()}>{m.common_action_save()}</Button>
	{/snippet}
</Dialog>
{#if dressing}
	{#await import("#lib/crew/CrewmateEditor.svelte") then { default: Editor }}
		<Editor bind:open={dressing} {seed} look={face} onsave={(next) => void (look = next)} />
	{/await}
{/if}

<style>
	.profile {
		display: flex;
		flex-direction: column;
		gap: 16px;
	}
	.who {
		display: flex;
		align-items: center;
		gap: 14px;
	}
	.who > :global(:last-child) {
		flex: 1;
	}
	.face {
		flex: none;
		padding: 4px;
		border: 0;
		border-radius: 16px;
		background: none;
	}
	.face:hover {
		background: var(--ca-action-hover);
	}
	.alone {
		display: flex;
		align-items: center;
		gap: 12px;
		padding-top: 14px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	p {
		flex: 1;
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.error {
		color: var(--ca-semantic-error);
	}
</style>
