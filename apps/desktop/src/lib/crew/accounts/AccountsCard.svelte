<!--
	The engine accounts of a crew server (#1266), in its settings: for each engine that takes several (Claude Code, Codex) the
	accounts it has, what state each is in, and the two edits: add an account (a subscription to sign in, or an API key the server
	checks with the provider and keeps) and sign one out. A server with one account looks as it always did, with an Add account
	button. Each crewmate chooses the accounts it runs on in its own profile.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Badge, Button, SegmentedControl, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import AccountSignIn from "./AccountSignIn.svelte";
	import {
		type AccountKind,
		type AccountsReply,
		type EngineAccount,
		accountName,
		addAccount,
		loadAccounts,
		removeAccount,
		stateText,
		viewOf,
	} from "./accounts.ts";

	let { hostKey }: { hostKey: string } = $props();

	let reply = $state<AccountsReply | null>(null);
	let error = $state("");
	/** The engine whose add form is open. */
	let adding = $state<string | null>(null);
	let label = $state("");
	let kind = $state<AccountKind>("subscription");
	let key = $state("");
	let busy = $state(false);
	/** The account whose sign-in terminal is open. */
	let signing = $state<{ engine: string; account: string } | null>(null);
	// The page's own clock: a hold that ended is not shown as one.
	const now = $derived(Math.floor(Date.now() / 1000));

	const engineName = (id: string) => builtinAgent(id)?.label ?? id;

	async function load() {
		try {
			reply = await loadAccounts(hostKey);
			error = "";
		} catch (e) {
			error = errText(e);
		}
	}
	onMount(() => void load());

	function open(engine: string) {
		adding = engine;
		label = "";
		kind = "subscription";
		key = "";
	}

	async function submit(engine: string) {
		busy = true;
		try {
			const made = await addAccount(hostKey, engine, label, kind === "api_key" ? key : undefined);
			// The key is hostd's from here: it is not kept in this screen.
			key = "";
			adding = null;
			await load();
			if (made.kind === "subscription" && !reply?.isolated) signing = { engine, account: made.id };
		} catch (e) {
			// A refused key is said with the server's reason in the app's language, and nothing was added.
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	async function remove(a: EngineAccount) {
		if (
			!(await confirmDialog(m.crew_accounts_remove_confirm({ label: accountName(a) }), {
				confirmLabel: m.crew_accounts_remove(),
				destructive: true,
			}))
		) {
			return;
		}
		try {
			await removeAccount(hostKey, a.id);
			if (signing?.account === a.id) signing = null;
			await load();
		} catch (e) {
			toast.error(errText(e));
		}
	}
</script>

{#if error}
	<Group title={m.crew_accounts_profile_label()}>
		<Row id="crew-accounts" label={m.crew_accounts_profile_label()} stack>
			<span class="state bad" role="alert">{m.crew_accounts_failed({ reason: error })}</span>
			<div class="acts">
				<Button
					size="sm"
					variant="outlined"
					onclick={() => {
						error = "";
						reply = null;
						void load();
					}}>{m.common_action_retry()}</Button
				>
			</div>
		</Row>
	</Group>
{:else if !reply}
	<Group title={m.crew_accounts_profile_label()}>
		<Row id="crew-accounts" label={m.crew_accounts_profile_label()} stack>
			<span class="state">{m.crew_accounts_loading()}</span>
		</Row>
	</Group>
{:else}
	<Group title={m.crew_accounts_profile_label()}>
		{#each reply.engines as e (e.engine)}
			<Row
				id={`crew-accounts-${e.engine}`}
				label={m.crew_accounts_title({ engine: engineName(e.engine) })}
				description={reply.isolated ? m.crew_accounts_isolated_hint() : m.crew_accounts_hint()}
				stack
			>
				<div class="body">
					<ul class="accounts">
						{#each e.accounts as a (a.id)}
							{@const view = viewOf(a, now)}
							<li class="account">
								<div class="who">
									<span class="name">{accountName(a)}</span>
									{#if !a.default}
										<Badge size="sm">
											{a.kind === "api_key"
												? m.crew_accounts_kind_api_key()
												: m.crew_accounts_kind_subscription()}
										</Badge>
									{/if}
									<span class="state" class:ok={view === "ready"} class:bad={view === "needs_signin"}>
										{stateText(a, now)}
									</span>
								</div>
								<div class="acts">
									{#if a.kind === "subscription" && view === "needs_signin" && !reply.isolated}
										<Button
											size="sm"
											variant="outlined"
											disabled={signing !== null}
											onclick={() => (signing = { engine: e.engine, account: a.id })}
										>
											{m.crew_accounts_sign_in()}
										</Button>
									{/if}
									{#if !a.default}
										<Button size="sm" variant="ghost" onclick={() => void remove(a)}>
											{m.crew_accounts_remove()}
										</Button>
									{/if}
								</div>
								{#if signing?.account === a.id}
									<AccountSignIn
										{hostKey}
										engine={e.engine}
										account={a.id}
										ondone={() => {
											signing = null;
											void load();
										}}
									/>
								{/if}
							</li>
						{/each}
					</ul>

					{#if adding === e.engine}
						<form
							class="add"
							onsubmit={(ev) => {
								ev.preventDefault();
								void submit(e.engine);
							}}
						>
							<TextField
								label={m.crew_accounts_label()}
								placeholder={m.crew_accounts_label_placeholder()}
								autocomplete="off"
								bind:value={label}
							/>
							<SegmentedControl
								aria-label={m.crew_accounts_kind()}
								size="sm"
								bind:value={kind}
								items={[
									{ value: "subscription", label: m.crew_accounts_kind_subscription() },
									{ value: "api_key", label: m.crew_accounts_kind_api_key() },
								]}
							/>
							{#if kind === "api_key"}
								<TextField
									type="password"
									label={m.crew_accounts_key()}
									description={m.crew_accounts_key_hint()}
									autocomplete="off"
									bind:value={key}
								/>
							{/if}
							<div class="acts">
								<Button
									size="sm"
									type="submit"
									disabled={busy || !label.trim() || (kind === "api_key" && !key.trim())}
								>
									{busy ? m.crew_accounts_adding() : m.common_action_add()}
								</Button>
								<Button size="sm" variant="ghost" onclick={() => ((adding = null), (key = ""))}>
									{m.common_action_cancel()}
								</Button>
							</div>
						</form>
					{:else}
						<div class="acts">
							<Button size="sm" variant="outlined" onclick={() => open(e.engine)}>
								{m.crew_accounts_add()}
							</Button>
						</div>
					{/if}
				</div>
			</Row>
		{/each}
	</Group>
{/if}

<style>
	.body {
		width: 100%;
		min-width: 0;
	}
	.accounts {
		display: flex;
		flex-direction: column;
		gap: 10px;
		margin: 0 0 10px;
		padding: 0;
		list-style: none;
	}
	.account {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 6px 12px;
	}
	.who {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px 8px;
		min-width: 0;
	}
	.name {
		font-size: 13px;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	.state {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.state.ok {
		color: var(--ca-text-primary);
	}
	.state.bad {
		color: var(--ca-semantic-error);
	}
	.acts {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
	}
	.add {
		display: flex;
		flex-direction: column;
		gap: 10px;
		max-width: 420px;
	}
</style>
