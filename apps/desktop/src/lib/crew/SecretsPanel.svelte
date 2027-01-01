<script lang="ts">
	import { onDestroy } from "svelte";
	import { draftOf, keepDraft } from "#lib/crew/formDraft.ts";
	/**
	 * A crewmate's or a group's secrets (R8, #705): each with how an agent gets it (a lease it reads one command at a time,
	 * or the environment), whether the owner revoked it, and the buttons that change that. Hostd sends names and state, never
	 * a value; a server from before leases sends no `secrets` list and the controls stay out (`secrets.ts`).
	 */
	import { Button, Checkbox, TextField, toast } from "@codeatlasdev/ui";
	import { Ban, RotateCcw, Trash2 } from "@lucide/svelte";
	import IconAction from "#lib/components/IconAction.svelte";
	import { errText } from "#lib/api.ts";
	import {
		deleteGroupSecret,
		envRows,
		isSecretName,
		moveAllSecrets,
		restoreSecret,
		revokeSecret,
		setSecret,
		setSecretMode,
		type SecretOwner,
		type SecretRow,
	} from "#lib/crew/secrets.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";

	let {
		hostKey,
		owner,
		rows,
		inherited = [],
		onchange,
	}: {
		hostKey: string;
		owner: SecretOwner;
		rows: SecretRow[];
		/** The secrets a crewmate also gets from its group: shown, changed from the group's own panel. */
		inherited?: SecretRow[];
		/** Something changed: read the list again. */
		onchange: () => void | Promise<void>;
	} = $props();

	const draftKey = () => `secrets:${hostKey}:${JSON.stringify(owner)}`;
	const was = draftOf<{ name: string; value: string; description: string; env: boolean; print: boolean }>(
		draftKey(),
	);
	let newName = $state(was?.name ?? "");
	let newValue = $state(was?.value ?? "");
	let newDescription = $state(was?.description ?? "");
	let asEnv = $state(was?.env ?? false);
	let allowPrint = $state(was?.print ?? false);
	let busy = $state(false);

	onDestroy(() =>
		keepDraft(
			draftKey(),
			newName || newValue || newDescription || asEnv || allowPrint
				? { name: newName, value: newValue, description: newDescription, env: asEnv, print: allowPrint }
				: undefined,
		),
	);

	const nameOk = $derived(isSecretName(newName.trim()));
	const inEnv = $derived(envRows(rows));
	const group = $derived("group" in owner ? owner.group : null);

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
			await onchange();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const add = () =>
		run(async () => {
			await setSecret(hostKey, owner, newName.trim(), {
				value: newValue,
				mode: asEnv ? "env" : "lease",
				...(newDescription.trim() ? { description: newDescription.trim() } : {}),
				allowPrint,
			});
			newName = newValue = newDescription = "";
			asEnv = allowPrint = false;
		});

	const revoke = (r: SecretRow) =>
		run(async () => {
			const ok = await confirmDialog(m.crew_secrets_revoke_confirm({ name: r.name }), {
				confirmLabel: m.crew_secrets_revoke(),
				destructive: true,
			});
			if (ok) await revokeSecret(hostKey, owner, r.name);
		});

	const restore = (r: SecretRow) => run(() => restoreSecret(hostKey, owner, r.name).then(() => undefined));
	const move = (r: SecretRow) =>
		run(() =>
			setSecretMode(hostKey, owner, r.name, r.mode === "env" ? "lease" : "env").then(() => undefined),
		);
	const moveAll = () => run(() => moveAllSecrets(hostKey, owner, "lease").then(() => undefined));

	const remove = (r: SecretRow) =>
		run(async () => {
			if (!group) return;
			const ok = await confirmDialog(m.crew_group_config_secret_remove_confirm({ name: r.name }), {
				confirmLabel: m.common_action_remove(),
				destructive: true,
			});
			if (ok) await deleteGroupSecret(hostKey, group, r.name);
		});
</script>

<p class="hint">{group ? m.crew_secrets_hint_group() : m.crew_secrets_hint_crewmate()}</p>

{#if inEnv.length}
	<div class="banner" role="status">
		<span>{m.crew_secrets_env_banner({ count: inEnv.length })}</span>
		<Button variant="outlined" size="sm" onclick={moveAll} disabled={busy}>{m.crew_secrets_move_all()}</Button
		>
	</div>
{/if}

{#snippet list(items: SecretRow[], editable: boolean)}
	{#each items as r (r.scope + r.name)}
		<div class="secret" class:revoked={r.revoked}>
			<div class="what">
				<code>{r.name}</code>
				<span class="chip" class:env={r.mode === "env"}>
					{r.mode === "env" ? m.crew_secrets_mode_env() : m.crew_secrets_mode_lease()}
				</span>
				{#if r.revoked}<span class="chip danger">{m.crew_secrets_revoked()}</span>{/if}
				{#if r.allowPrint}<span class="chip">{m.crew_secrets_may_print()}</span>{/if}
				{#if r.leases > 0}<span class="chip">{m.crew_secrets_in_use({ count: r.leases })}</span>{/if}
				{#if r.description}<span class="desc">{r.description}</span>{/if}
			</div>
			{#if editable}
				<div class="buttons">
					{#if r.revoked}
						<IconAction
							label={m.crew_secrets_restore()}
							icon={RotateCcw}
							disabled={busy}
							onclick={() => void restore(r)}
						/>
					{:else}
						<Button variant="ghost" tone="neutral" size="sm" onclick={() => void move(r)} disabled={busy}>
							{r.mode === "env" ? m.crew_secrets_to_lease() : m.crew_secrets_to_env()}
						</Button>
						<IconAction
							label={m.crew_secrets_revoke()}
							icon={Ban}
							disabled={busy}
							onclick={() => void revoke(r)}
						/>
					{/if}
					{#if group}
						<IconAction
							label={m.crew_group_config_secret_remove({ name: r.name })}
							icon={Trash2}
							onclick={() => void remove(r)}
						/>
					{/if}
				</div>
			{/if}
		</div>
	{/each}
{/snippet}

{@render list(rows, true)}
{#if !rows.length && !inherited.length}
	<p class="hint">{m.crew_group_config_secrets_none()}</p>
{/if}
{#if inherited.length}
	<h5>{m.crew_secrets_inherited()}</h5>
	{@render list(inherited, false)}
{/if}

<div class="add">
	<TextField
		placeholder={m.crew_secrets_name()}
		autocomplete="off"
		bind:value={newName}
		aria-label={m.crew_secrets_name()}
	/>
	<TextField
		type="password"
		autocomplete="off"
		placeholder={m.crew_secrets_value()}
		bind:value={newValue}
		aria-label={m.crew_secrets_value()}
	/>
	<TextField
		placeholder={m.crew_secrets_description()}
		autocomplete="off"
		bind:value={newDescription}
		aria-label={m.crew_secrets_description()}
	/>
	<Checkbox bind:checked={asEnv} label={m.crew_secrets_env_option()} />
	<Checkbox bind:checked={allowPrint} label={m.crew_secrets_print_option()} />
	<Button variant="outlined" size="sm" onclick={add} disabled={busy || !nameOk || !newValue}>
		{m.crew_group_config_secret_set()}
	</Button>
</div>

<style>
	.hint {
		margin: 0;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-secondary);
	}
	h5 {
		margin: 8px 0 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.banner {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		padding: 8px 10px;
		border-radius: 8px;
		font-size: 12.5px;
		background: var(--ca-surface-sunken);
		border: 0.5px solid var(--ca-semantic-warning, var(--ca-outline-subtle));
	}
	.banner > :global(.ca-btn) {
		flex: none;
	}
	.secret {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		font-size: 12.5px;
	}
	.secret.revoked code {
		text-decoration: line-through;
		opacity: 0.7;
	}
	.what {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		min-width: 0;
	}
	.desc {
		color: var(--ca-text-secondary);
	}
	.chip {
		padding: 1px 7px;
		border-radius: 999px;
		font-size: 11px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
	.chip.env {
		color: var(--ca-semantic-warning, var(--ca-text-primary));
	}
	.chip.danger {
		color: var(--ca-semantic-error);
	}
	.buttons {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: none;
	}
	.add {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 8px;
		align-items: center;
	}
	.add > :global(.ca-btn) {
		justify-self: end;
	}
</style>
