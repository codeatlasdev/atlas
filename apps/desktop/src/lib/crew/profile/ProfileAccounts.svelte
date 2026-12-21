<!--
	The engine accounts one crewmate runs on (#1266), a row of its profile: the accounts it may use in the order it tries them
	(drag a row, or use the keyboard, to change it), what state each is in, and a Select to put another one in. When one is at
	its plan limit the crewmate moves to the next. Saved at once. Shown for an engine that takes several accounts (Claude Code,
	Codex); on a server where crewmates run as their own Linux users the sign-in of an account is this crewmate's own, so a
	signed-out subscription account offers its sign-in here.
-->
<script lang="ts">
	import { Button, IconButton, Select, SortableList } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import AccountSignIn from "#lib/crew/accounts/AccountSignIn.svelte";
	import {
		type AccountsReply,
		type EngineAccount,
		accountName,
		listToSave,
		loadAccounts,
		poolOf,
		stateText,
		toggled,
		viewOf,
	} from "#lib/crew/accounts/accounts.ts";
	import { engineKindOf } from "#lib/crew/profile/engine.ts";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, settings, hostKey }: { crewmate: Crewmate; settings: CrewmateSettings; hostKey: string } =
		$props();

	const kind = $derived(engineKindOf(crewmate));
	let reply = $state<AccountsReply | null>(null);
	let error = $state("");
	let signing = $state<string | null>(null);
	// The page's own clock: a hold that ended is not shown as one.
	const now = $derived(Math.floor(Date.now() / 1000));

	const accounts = $derived<EngineAccount[]>(reply?.engines.find((e) => e.engine === kind)?.accounts ?? []);
	const pool = $derived(poolOf(crewmate, accounts));
	const byId = (id: string) => accounts.find((a) => a.id === id);
	const addable = $derived(accounts.filter((a) => !pool.includes(a.id)));
	const saving = $derived(settings.accountsField.status === "saving");

	async function load() {
		try {
			reply = await loadAccounts(hostKey, crewmate);
			error = "";
		} catch (e) {
			error = errText(e);
		}
	}
	// A crewmate or an engine change asks again: the accounts are the engine's.
	$effect(() => {
		void crewmate.id;
		void kind;
		reply = null;
		void load();
	});

	// A refusal is said by the row's save status, and the list stays as it was.
	const save = (ids: string[]) => void settings.saveAccounts(crewmate, listToSave(ids, accounts));
</script>

{#if reply === null && error}
	<div class="row">
		<div class="row-text">
			<span class="row-label">{m.crew_accounts_profile_label()}</span>
			<span class="row-hint bad" role="alert">{m.crew_accounts_failed({ reason: error })}</span>
		</div>
	</div>
{:else if reply !== null && accounts.length > 0}
	<div class="row stack">
		<div class="row-text">
			<span class="row-label">
				{m.crew_accounts_profile_label()}
				<SaveStatus field={settings.accountsField} />
			</span>
			<span class="row-hint">
				{accounts.length < 2
					? m.crew_accounts_profile_single({ engine: builtinAgent(kind)?.label ?? kind })
					: m.crew_accounts_profile_hint({ name: crewmate.name })}
			</span>
		</div>
		{#if accounts.length > 1}
			<div class="body">
				<SortableList
					variant="rows"
					label={m.crew_accounts_profile_label()}
					items={pool}
					getId={(id) => id}
					getLabel={(id) => (byId(id) ? accountName(byId(id)!) : id)}
					onreorder={({ from, to }) => {
						const next = [...pool];
						const [item] = next.splice(from, 1);
						next.splice(to, 0, item!);
						save(next);
					}}
				>
					{#snippet item(id)}
						{@const a = byId(id)}
						{#if a}
							{@const view = viewOf(a, now)}
							<div class="account">
								<span class="text">
									<span class="name">{accountName(a)}</span>
									<span class="state" class:ok={view === "ready"} class:bad={view === "needs_signin"}>
										{stateText(a, now)}
									</span>
								</span>
								{#if a.kind === "subscription" && view === "needs_signin"}
									<Button
										size="sm"
										variant="outlined"
										disabled={signing !== null}
										onclick={() => (signing = a.id)}
									>
										{m.crew_accounts_sign_in()}
									</Button>
								{/if}
								{#if pool.length > 1}
									<IconButton
										size="sm"
										variant="ghost"
										aria-label={m.crew_accounts_remove_from_pool({ name: accountName(a) })}
										disabled={saving}
										onclick={() => save(toggled(pool, id, false))}
									>
										<X size={14} aria-hidden="true" />
									</IconButton>
								{/if}
							</div>
							{#if signing === a.id}
								<AccountSignIn
									{hostKey}
									engine={kind}
									account={a.id}
									{crewmate}
									ondone={() => {
										signing = null;
										void load();
									}}
								/>
							{/if}
						{/if}
					{/snippet}
				</SortableList>
				{#if addable.length > 0}
					<div class="add">
						<Select
							size="sm"
							aria-label={m.crew_accounts_profile_add()}
							placeholder={m.crew_accounts_profile_add()}
							value=""
							disabled={saving}
							options={addable.map((a) => ({ value: a.id, label: accountName(a) }))}
							onchange={(v) => v && save(toggled(pool, v, true))}
						/>
					</div>
				{/if}
			</div>
		{/if}
	</div>
{/if}

<style>
	.stack {
		flex-direction: column;
		align-items: stretch;
		gap: 10px;
	}
	.body {
		display: flex;
		flex-direction: column;
		gap: 10px;
		max-width: 420px;
	}
	.account {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
	}
	.text {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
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
	.add {
		width: 220px;
	}
	.bad {
		color: var(--ca-semantic-error);
	}
</style>
