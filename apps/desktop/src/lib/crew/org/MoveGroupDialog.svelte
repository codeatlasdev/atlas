<script lang="ts">
	/**
	 * MoveGroupDialog — which crew group a crewmate is in: the default group or one of its server's groups. Mounted by
	 * `moveToGroup` and gone once closed. Moving into a paused group holds the crewmate (hostd's rule), which the dialog
	 * says before it is chosen.
	 */
	import { Button, Dialog, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { setGroup } from "#lib/crew/org/groupActions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey, crewmateId, onclose }: { hostKey: string; crewmateId: string; onclose: () => void } =
		$props();

	const server = $derived(crew.servers.find((s) => s.key === hostKey));
	const crewmate = $derived(server?.crewmates.find((c) => c.id === crewmateId));
	const groups = $derived(server?.groups ?? []);
	// "" is the default group.
	let picked = $state<string | undefined>(undefined);
	const current = $derived(crewmate?.group ?? "");
	const choice = $derived(picked ?? current);
	let open = $state(true);
	let busy = $state(false);

	let closed = false;
	function close() {
		if (closed) return;
		closed = true;
		open = false;
		onclose();
	}

	async function move() {
		busy = true;
		try {
			await setGroup(hostKey, crewmateId, choice === "" ? null : choice);
			const name =
				choice === "" ? m.crew_org_group_default() : (groups.find((g) => g.id === choice)?.name ?? "");
			toast.success(m.crew_org_group_moved({ crewmate: crewmate?.name ?? "", group: name }));
			close();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}
</script>

<Dialog
	bind:open
	onOpenChange={(o) => !o && close()}
	title={m.crew_org_group_move_title({ name: crewmate?.name ?? "" })}
	size="sm"
>
	<fieldset class="choices" disabled={busy}>
		<legend class="sr">{m.crew_org_group_move_legend()}</legend>
		<label class="choice">
			<input type="radio" name="group" value="" checked={choice === ""} onchange={() => (picked = "")} />
			<span>{m.crew_org_group_default()}</span>
		</label>
		{#each groups as g (g.id)}
			<label class="choice">
				<input
					type="radio"
					name="group"
					value={g.id}
					checked={choice === g.id}
					onchange={() => (picked = g.id)}
				/>
				<span>{g.name}</span>
				{#if g.status === "paused"}<span class="hint">{m.crew_status_paused()}</span>{/if}
			</label>
		{/each}
	</fieldset>
	{#if groups.length === 0}
		<p class="hint">{m.crew_org_group_move_none()}</p>
	{/if}
	{#snippet actions()}
		<Button variant="ghost" onclick={close}>{m.common_action_cancel()}</Button>
		<Button loading={busy} disabled={busy || choice === current} onclick={() => void move()}>
			{m.crew_org_group_move_confirm()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.choices {
		display: flex;
		flex-direction: column;
		gap: 6px;
		border: none;
		margin: 0;
		padding: 0;
	}
	.choice {
		display: flex;
		align-items: center;
		gap: 8px;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	.hint {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.sr {
		position: absolute;
		width: 1px;
		height: 1px;
		overflow: hidden;
		clip-path: inset(50%);
	}
</style>
