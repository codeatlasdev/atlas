<!--
	A task that did not start because its engine cannot work on the crew server (hostd's `crew.engine.needs_signin` and
	`crew.engine.not_installed`): the crewmate says so in its own voice and the button does the one thing that fixes it.
	Connect runs the engine's own sign-in terminal (the sign-in every client shares, `crew_engine_login`), asks the engine
	again when that terminal ends, and offers Retry once it is signed in. Not installed installs it where Atlas can
	(a crew server) and names the command where it cannot. Above the message box it says the same before anything is
	sent (`before`): there is no task yet, so nothing to send again.
-->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
	import { m } from "#lib/i18n/m.ts";
	import { DEFAULT_ACCOUNT, taskAccountName } from "#lib/crew/accounts/accounts.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { ChatState } from "./chat.svelte.ts";
	import {
		type EngineSetup,
		engineIdOf,
		engineLabel,
		engineSetupOf,
		engineState,
		installCommand,
		installEngine,
		startLogin,
	} from "./engineSetup.ts";
	import { watchSigninPty, writeSigninLine } from "#lib/crew/onboarding/signinPty.ts";

	let {
		task: t,
		before,
		crewmate,
		hostKey,
		chat,
		onready,
	}: {
		task?: CrewmateTask;
		/** What is wrong, known before a message is sent. */
		before?: EngineSetup;
		crewmate: Crewmate;
		hostKey: string;
		chat: ChatState;
		/** The engine can work now. */
		onready?: () => void;
	} = $props();

	const engine = $derived(engineIdOf(crewmate));
	const label = $derived(engineLabel(engine));
	const server = $derived(crew.servers.find((s) => s.key === hostKey)?.name ?? "");
	/** The engine account the task was on (#1266): the sign-in is that account's, and the card names it. `undefined` for the default sign-in. */
	const account = $derived(
		t?.run?.account && t.run.account.id !== DEFAULT_ACCOUNT ? t.run.account.id : undefined,
	);
	const accountName = $derived(taskAccountName(t?.run?.account));
	/** What is wrong now: the task's own word, changed by what the engine says after an install. */
	let moved = $state<EngineSetup | undefined>();
	const kind = $derived(moved ?? before ?? (t && engineSetupOf(t)));
	let phase = $state<"idle" | "opening" | "waiting" | "installing" | "ready" | "still">("idle");
	let stop: (() => void) | undefined;
	$effect(() => () => stop?.());
	/** The sign-in terminal while it runs: what it printed (escapes stripped) and the line being typed. */
	let pty = $state<string | undefined>();
	let output = $state("");
	let typed = $state("");

	async function recheck() {
		stop?.();
		stop = undefined;
		pty = undefined;
		try {
			const state = await engineState(hostKey, crewmate, engine, account);
			if (state === "signed_in") {
				phase = "ready";
				onready?.();
			}
			else if (state === "needs_signin") {
				moved = "needs_signin";
				phase = "still";
			} else phase = "still";
		} catch (e) {
			toast.error(errText(e));
			phase = "still";
		}
	}

	async function connect() {
		phase = "opening";
		try {
			const id = await startLogin(hostKey, crewmate, engine, account);
			stop?.();
			output = "";
			typed = "";
			pty = id;
			stop = watchSigninPty(
				id,
				(text) => (output += text),
				() => void recheck(),
			);
			phase = "waiting";
		} catch (e) {
			toast.error(errText(e));
			phase = "idle";
		}
	}

	async function install() {
		phase = "installing";
		try {
			await installEngine(hostKey, engine);
		} catch (e) {
			toast.error(errText(e));
			phase = "idle";
			return;
		}
		await recheck();
	}
</script>

<div class="setup" role="group" aria-label={label}>
	{#if kind === "not_installed"}
		<div class="bubble in ca-selectable">{m.crew_chat_engine_not_installed({ engine: label, server })}</div>
		{#if phase === "installing"}
			<div class="facts">{m.crew_chat_engine_installing({ engine: label })}</div>
		{:else if hostKey}
			<div class="actions">
				<Button size="sm" onclick={() => void install()}>
					{m.crew_chat_engine_install({ engine: label })}
				</Button>
			</div>
		{:else}
			<div class="facts">
				<code>{m.crew_chat_engine_install_hint({ server, command: installCommand(engine) })}</code>
			</div>
		{/if}
	{:else}
		<div class="bubble in ca-selectable">
			{account && accountName
				? m.crew_accounts_signin_for({ engine: label, name: accountName, server })
				: m.crew_chat_engine_needs_signin({ engine: label, server })}
		</div>
		{#if phase === "ready"}
			<div class="facts">{m.crew_chat_engine_connected({ engine: label })}</div>
		{:else}
			<div class="actions">
				<Button
					size="sm"
					disabled={phase === "opening" || phase === "waiting"}
					onclick={() => void connect()}
				>
					{m.crew_chat_engine_connect({ engine: label })}
				</Button>
				{#if phase === "waiting"}
					<Button size="sm" variant="ghost" onclick={() => void recheck()}>
						{m.crew_onboarding_check_again()}
					</Button>
				{/if}
			</div>
			{#if phase === "waiting" && pty}
				<div class="term">
					<pre
						aria-live="polite"
						aria-label={m.crew_onboarding_engine_sign_in_terminal_output()}>{output}</pre>
					<input
						class="atlas-field"
						type="text"
						placeholder={m.crew_onboarding_engine_sign_in_type_here_and_press_enter()}
						aria-label={m.crew_onboarding_engine_sign_in_terminal_input()}
						bind:value={typed}
						onkeydown={(e) => {
							if (e.key !== "Enter" || !pty) return;
							void writeSigninLine(pty, typed);
							typed = "";
						}}
					/>
				</div>
				<div class="facts">{m.crew_chat_engine_connecting()}</div>
			{:else if phase === "waiting"}
				<div class="facts">{m.crew_chat_engine_connecting()}</div>
			{:else if phase === "still"}
				<div class="facts">{m.crew_chat_engine_still_signed_out({ engine: label })}</div>
			{/if}
		{/if}
	{/if}
	{#if phase === "ready" && t}
		<div class="actions">
			<Button size="sm" onclick={() => void chat.retryTask(t)}>{m.common_action_retry()}</Button>
		</div>
	{/if}
</div>

<style>
	.setup {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 4px;
		min-width: 0;
	}
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px;
		margin-top: 2px;
	}
	.term {
		width: min(420px, 100%);
		border: 1px solid var(--ca-outline-subtle);
		border-radius: 8px;
		overflow: hidden;
	}
	.term pre {
		margin: 0;
		padding: 8px 10px;
		min-height: 72px;
		max-height: 220px;
		overflow-y: auto;
		background: var(--ca-surface-sunken);
		font-family: monospace;
		font-size: 11.5px;
		line-height: 1.5;
		white-space: pre-wrap;
		word-break: break-all;
	}
	.term input {
		width: 100%;
		font-family: var(--mono);
		font-size: 12px;
	}
	.facts {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		min-width: 0;
		overflow-wrap: anywhere;
	}
</style>
