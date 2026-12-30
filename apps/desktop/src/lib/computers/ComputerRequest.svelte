<!--
	Somebody typed the code of this computer: who, what it will be able to do, Allow or Refuse. Refusing is the safe
	answer, it has the focus, and Enter never allows.
-->
<script lang="ts">
	import { Button, Dialog, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { answer as send } from "./actions.ts";
	import { computers } from "./computers.svelte.ts";
	import ComputerMark from "./ComputerMark.svelte";
	import { osName } from "./view.ts";

	const request = $derived(computers.requests[0]);

	function answer(allow: boolean) {
		if (!request) return;
		void send(request.request, allow).catch((e) => toast.error(errText(e)));
	}
</script>

<Dialog
	open={!!request}
	onOpenChange={(o) => !o && answer(false)}
	title={m.computers_request_title({ name: request?.name ?? "" })}
	size="sm"
>
	{#if request}
		<div class="who">
			<ComputerMark link="connecting" />
			<div>
				<b>{request.name}</b>
				<span>{osName(request.os)}</span>
			</div>
		</div>
		<p>{m.computers_request_can()}</p>
		<ul>
			<li>{m.computers_request_files()}</li>
			<li>{m.computers_request_commands()}</li>
			<li>{m.computers_request_agents()}</li>
		</ul>
		<p class="warn">{m.computers_request_only_yours()}</p>
	{/if}
	{#snippet actions()}
		{#if request?.tail}
			<span class="check">{m.computers_check_tail({ tail: request.tail })}</span>
		{/if}
		<!-- Enter on Allow does nothing: only a press on it allows. -->
		<Button
			variant="outlined"
			tone="neutral"
			onkeydown={(e: KeyboardEvent) => e.key === "Enter" && e.preventDefault()}
			onclick={() => answer(true)}
		>
			{m.computers_request_allow()}
		</Button>
		<!-- svelte-ignore a11y_autofocus -->
		<Button autofocus onclick={() => answer(false)}>{m.computers_request_refuse()}</Button>
	{/snippet}
</Dialog>

<style>
	.who {
		display: flex;
		align-items: center;
		gap: 12px;
		margin-bottom: 12px;
	}
	.who div {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.who b {
		overflow-wrap: anywhere;
	}
	.who span,
	.warn {
		color: var(--ca-text-secondary);
		font-size: 12px;
	}
	.check {
		margin-inline-end: auto;
		align-self: center;
		font-size: 13px;
		font-weight: 600;
	}
	p {
		margin: 0;
		font-size: 13px;
	}
	ul {
		margin: 6px 0 10px;
		padding-left: 18px;
		font-size: 13px;
		line-height: 1.6;
	}
</style>
