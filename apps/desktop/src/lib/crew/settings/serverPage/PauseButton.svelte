<!--
  Pause or resume the crew of one server, in the header of its page: the one control for it. The tooltip says what a
  press does, or why it is off.
-->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { Pause, Play } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import Tip from "#lib/components/Tip.svelte";
	import { ownerOnlyReason } from "#lib/crew/people/people.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey }: { hostKey: string } = $props();
	const id = $props.id();

	const server = $derived(crewServerLabel(crew.servers.find((h) => h.key === hostKey)?.name ?? ""));
	const paused = $derived(crew.isPaused(hostKey));
	// Why it is off: what `mayPause` asks (the device's scope, the person's role), then the server itself.
	const reason = $derived(
		crew.scopeReason(hostKey, "act") ??
			ownerOnlyReason(hostKey, server) ??
			(crew.serverOk(hostKey)
				? null
				: crew.servers.find((h) => h.key === hostKey)?.conn === "updating"
					? m.crew_access_hero_updating({ server })
					: m.crew_access_hero_offline({ server })),
	);
	const tip = $derived(
		reason ??
			(paused ? m.settings_agents_crew_pause_hint_paused() : m.settings_agents_crew_pause_hint_running()),
	);
	let busy = $state(false);

	async function toggle() {
		busy = true;
		try {
			await (paused ? crew.resumeServer(hostKey) : crew.pauseServer(hostKey));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}
</script>

<Tip label={tip}>
	{#snippet child(props)}
		<!-- The tooltip hangs on the wrapper: a button that is off takes no pointer and no focus. -->
		<span {...props} class="wrap" data-setting="crew-paused" tabindex={reason ? 0 : undefined}>
			<Button
				size="sm"
				variant={paused ? "filled" : "outlined"}
				disabled={busy || reason !== null}
				aria-describedby={id}
				onclick={() => void toggle()}
			>
				{#snippet leading()}
					{#if paused}<Play size={13} aria-hidden="true" />{:else}<Pause size={13} aria-hidden="true" />{/if}
				{/snippet}
				{paused ? m.crew_server_page_resume_this() : m.crew_server_page_pause_this()}
			</Button>
			<span {id} hidden>{tip}</span>
		</span>
	{/snippet}
</Tip>

<style>
	.wrap {
		position: relative;
		display: inline-flex;
		border-radius: 8px;
	}
	.wrap:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	/* Where a settings search lands: a ring that fades, so only its opacity moves. */
	.wrap:global(.flash)::after {
		content: "";
		position: absolute;
		inset: -4px;
		border: 2px solid var(--ca-brand-main);
		border-radius: 12px;
		opacity: 0;
		pointer-events: none;
		animation: ring 1.4s ease-out;
	}
	@keyframes ring {
		0%,
		40% {
			opacity: 1;
		}
	}
</style>
