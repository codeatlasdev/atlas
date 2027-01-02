<!--
  The way back to a server setup that was left: what it is, how it stands, Resume and Discard. The same row in Help and
  on "Computers and servers"; nothing when nothing is unfinished.
-->
<script lang="ts">
	import { Button, Spinner } from "@codeatlasdev/ui";
	import { Server } from "@lucide/svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { pendingSetup, pendingState } from "./pending.ts";
	import { m } from "#lib/i18n/m.ts";

	let { onleave }: { onleave?: () => void } = $props();

	const pending = $derived(pendingSetup());
</script>

{#if pending}
	<div class="pending" data-testid="pending-setup">
		{#if pending.state === "installing"}<Spinner size={16} />{:else}<Server
				size={16}
				aria-hidden="true"
			/>{/if}
		<div class="text">
			<b>{m.onboarding_pending_title({ name: pending.name })}</b>
			<span>{pendingState(pending.state)}</span>
		</div>
		{#if pending.state !== "installing"}
			<Button size="sm" variant="ghost" onclick={() => crewOnboarding.discard()}>
				{m.onboarding_pending_discard()}
			</Button>
		{/if}
		<Button
			size="sm"
			onclick={() => {
				onleave?.();
				crewOnboarding.resume();
			}}
		>
			{m.onboarding_pending_resume()}
		</Button>
	</div>
{/if}

<style>
	.pending {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px;
		padding: 10px var(--inset, 13px);
		border: 1px solid var(--ca-outline-subtle);
		border-radius: 12px;
	}
	.text {
		flex: 1;
		min-width: 12em;
		display: flex;
		flex-direction: column;
		gap: 2px;
		font-size: 13px;
	}
	.text b {
		overflow-wrap: anywhere;
		font-weight: 600;
	}
	.text span {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
</style>
