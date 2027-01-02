<!--
  "Add a crew server" from inside the app: a dialog that keeps the app around it. The connect form, the install steps
  and the engines are the setup's own; Cancel or Esc goes back to where the person was with everything kept, and an
  install that has started goes on.
-->
<script lang="ts">
	import { Button, Dialog, toast } from "@codeatlasdev/ui";
	import { api, errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { moreBelow } from "#lib/shell/moreBelow.ts";
	import ConnectStep from "./ConnectStep.svelte";
	import EngineStep from "./EngineStep.svelte";
	import EngineSignIn from "./EngineSignIn.svelte";
	import InstallChecklist from "./InstallChecklist.svelte";
	import { stepDocs } from "./docsLinks.ts";
	import type { Onboarding } from "./onboarding.svelte.ts";

	let { ob }: { ob: Onboarding } = $props();

	/** While it runs there is nothing to type: the steps take the form's place. A failure brings the form back. */
	const installing = $derived(
		ob.mode === "ssh" && (ob.installRunning || (ob.installDone && ob.browsersFailure === null)),
	);
	const away = $derived(
		ob.installRunning
			? m.crew_onboarding_dialog_background()
			: ob.step === "ready"
				? m.common_action_done()
				: ob.step === "connect"
					? m.common_action_cancel()
					: m.crew_onboarding_dialog_later(),
	);
</script>

<Dialog
	open
	size="lg"
	title={ob.meta.headline}
	data-testid="add-server"
	onOpenChange={(o) => !o && ob.leave()}
>
	<div class="crew-onboarding add-server more-below" {@attach moreBelow}>
		<p class="lead">
			{ob.meta.body}
			<button
				class="text-link"
				onclick={() => api.openUrl(stepDocs(ob.step)).catch((e) => toast.error(errText(e)))}
			>
				{m.crew_onboarding_docs()}
			</button>
		</p>
		{#if ob.step === "connect"}
			{#if installing}
				<p class="target">{ob.sshTarget}</p>
				<InstallChecklist
					list
					done={ob.install.done}
					active={ob.install.active}
					failed={ob.failedPhase}
					browsers={ob.browsers}
				/>
			{:else}
				<ConnectStep {ob} />
			{/if}
		{:else if ob.step === "engine"}
			{#if ob.signinActive}
				<EngineSignIn {ob} />
			{:else}
				<EngineStep {ob} />
			{/if}
		{/if}
		{#if ob.primary.reason}
			<p class="field-hint">{ob.primary.reason}</p>
		{/if}
	</div>
	{#snippet actions()}
		<Button variant="ghost" onclick={ob.leave}>{away}</Button>
		<Button onclick={ob.primary.run} disabled={ob.primary.disabled} loading={ob.primary.busy}>
			{ob.primary.label}
		</Button>
	{/snippet}
</Dialog>

<style>
	.add-server {
		display: flex;
		flex-direction: column;
		gap: 16px;
	}
	.lead {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.lead .text-link {
		padding: 0;
		margin-left: 4px;
		font-size: 13px;
	}
	.target {
		margin: 0;
		font-family: var(--ca-font-mono);
		font-size: 13px;
		overflow-wrap: anywhere;
	}
	.add-server :global(.engine-list) {
		margin-bottom: 0;
	}
	.add-server :global(.signin-panel) {
		height: auto;
		padding: 0;
	}
</style>
