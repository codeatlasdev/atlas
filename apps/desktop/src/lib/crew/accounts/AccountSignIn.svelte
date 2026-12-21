<!--
	The sign-in terminal of one engine account (`crew_engine_login {account}`): the engine's own login command on the crew
	server, shown inline. What it prints is read here and a line typed here goes back to it; when it ends the server is asked
	whether the account is signed in now (`ondone`). A crewmate is named where the server runs crewmates as their own Linux
	users: the sign-in is then that crewmate's.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import { startLogin } from "#lib/crew/chat/engineSetup.ts";
	import { watchSigninPty, writeSigninLine } from "#lib/crew/onboarding/signinPty.ts";
	import { m } from "#lib/i18n/m.ts";
	import { type AccountState, accountState } from "./accounts.ts";

	let {
		hostKey,
		engine,
		account,
		crewmate,
		ondone,
	}: {
		hostKey: string;
		engine: string;
		account: string;
		crewmate?: Pick<Crewmate, "id" | "hook_task_unbound">;
		ondone: (state: AccountState | "closed") => void;
	} = $props();

	let pty = $state<string | undefined>();
	let output = $state("");
	let typed = $state("");
	let stop: (() => void) | undefined;

	async function finished() {
		stop?.();
		stop = undefined;
		pty = undefined;
		try {
			ondone(await accountState(hostKey, engine, account, crewmate));
		} catch (e) {
			toast.error(errText(e));
			ondone("unknown");
		}
	}

	onMount(() => {
		void (async () => {
			try {
				const id = await startLogin(hostKey, crewmate, engine, account);
				pty = id;
				stop = watchSigninPty(
					id,
					(text) => (output += text),
					() => void finished(),
				);
			} catch (e) {
				toast.error(errText(e));
				ondone("closed");
			}
		})();
		return () => stop?.();
	});

	function send() {
		if (!pty) return;
		void writeSigninLine(pty, typed);
		typed = "";
	}
</script>

<div class="term">
	<pre aria-live="polite" aria-label={m.crew_accounts_sign_in_output()}>{output}</pre>
	<TextField
		size="sm"
		width="full"
		autocomplete="off"
		placeholder={m.crew_accounts_sign_in_type_here()}
		aria-label={m.crew_accounts_sign_in_type_here()}
		bind:value={typed}
		onkeydown={(e: KeyboardEvent) => e.key === "Enter" && send()}
	/>
	<div class="actions">
		<Button size="sm" variant="ghost" onclick={() => void finished()}>{m.crew_accounts_check_again()}</Button>
		<Button size="sm" variant="ghost" onclick={() => ondone("closed")}>{m.common_action_close()}</Button>
	</div>
</div>

<style>
	.term {
		display: flex;
		flex-direction: column;
		gap: 6px;
		width: min(460px, 100%);
	}
	pre {
		margin: 0;
		padding: 8px 10px;
		min-height: 72px;
		max-height: 220px;
		overflow-y: auto;
		border: 1px solid var(--ca-outline-subtle);
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		font-family: monospace;
		font-size: 11.5px;
		line-height: 1.5;
		white-space: pre-wrap;
		word-break: break-all;
	}
	.actions {
		display: flex;
		gap: 4px;
	}
</style>
