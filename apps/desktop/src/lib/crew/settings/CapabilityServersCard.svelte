<!--
  The external MCP servers of a crew server (#704), in Settings > Atlas Crew: the owner registers a server, says what each
  of its tools does (reads, or acts outside the work tree) and whether its answers can be trusted, and gives it to every
  crewmate. A crewmate's own page (Tools) switches it for that crewmate. Only the owner writes these, on the computer:
  hostd refuses an agent's connection and a phone. A server runs as the crewmate's own user, through that crewmate's
  network rules. A server that needs a secret names it (never its value): the secrets broker leases it when the server
  starts, and it is in no config file and not in the agent's environment.
-->
<script lang="ts">
	import { Button, Switch, TextField, toast } from "@codeatlasdev/ui";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { CapabilitiesState } from "#lib/crew/capabilities.svelte.ts";
	import { emptyForm, formOf, type ServerDef, type ServerForm } from "#lib/crew/capabilities.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey }: { hostKey: string } = $props();

	const caps = $derived(new CapabilitiesState(hostKey, null));
	let form = $state<ServerForm | null>(null);
	/** The name being edited: its field is fixed (a rename is a delete and an add). */
	let editing = $state<string | null>(null);
	let saving = $state(false);

	$effect(() => {
		void crew.capabilitiesRev;
		void caps.load();
	});

	const crewAllows = (name: string): boolean =>
		caps.list?.grants.some((g) => g.scope === "crew" && g.entries.some((e) => e.id === `allow:${name}`)) ??
		false;

	function edit(def: ServerDef | null) {
		form = def ? formOf(def) : emptyForm();
		editing = def?.name ?? null;
	}

	async function save() {
		if (!form) return;
		saving = true;
		const ok = await caps.saveServer(form);
		saving = false;
		if (ok) form = null;
		else toast.error(caps.error);
	}

	async function remove(def: ServerDef) {
		if (
			!(await confirmDialog(m.crew_capabilities_server_delete_confirm({ name: def.label }), {
				confirmLabel: m.common_action_delete(),
				destructive: true,
			}))
		)
			return;
		if (!(await caps.deleteServer(def.name))) toast.error(caps.error);
	}

	async function everyone(def: ServerDef, on: boolean) {
		if (!(await caps.setServerForCrew(def.name, on))) toast.error(caps.error);
	}
</script>

{#if crew.servers.find((h) => h.key === hostKey)?.capabilitiesCap}
	<Group title={m.crew_capabilities_servers_title()}>
		<Row
			id="crew-capability-servers-{hostKey}"
			label={m.crew_capabilities_owner_label()}
			description={m.crew_capabilities_owner_hint()}
		>
			<Button size="sm" variant="ghost" onclick={() => edit(null)} disabled={form !== null}>
				{m.crew_capabilities_server_add()}
			</Button>
		</Row>

		<p class="warn" role="note">{m.crew_capabilities_trust_warning()}</p>

		{#each caps.list?.servers ?? [] as def (def.name)}
			<Row
				label={def.label}
				description={def.error
					? m.crew_capabilities_server_broken({ error: def.error })
					: `${def.command} ${def.args.join(" ")}`.trim()}
			>
				{#if !def.error}
					<label class="every">
						<Switch
							aria-label={m.crew_capabilities_server_everyone({ server: def.label })}
							checked={crewAllows(def.name)}
							onchange={(on) => void everyone(def, on)}
						/>
						<span>{m.crew_capabilities_server_everyone_short()}</span>
					</label>
					<Button size="sm" variant="ghost" onclick={() => edit(def)}>{m.common_action_edit()}</Button>
				{/if}
				<Button size="sm" variant="ghost" onclick={() => void remove(def)}>{m.common_action_remove()}</Button>
			</Row>
			{#if def.secrets.length > 0}
				<p class="warn" role="note">
					{m.crew_capabilities_server_needs({ secrets: def.secrets.join(", ") })}
				</p>
			{/if}
			{#each def.warnings as w (w)}
				{#if w === "unpinned_version"}
					<p class="warn" role="note">{m.crew_capabilities_warning_unpinned({ server: def.label })}</p>
				{/if}
			{/each}
		{/each}

		{#if form}
			<form
				class="form"
				onsubmit={(e) => {
					e.preventDefault();
					void save();
				}}
			>
				<TextField
					label={m.crew_capabilities_form_name()}
					bind:value={form.name}
					disabled={editing !== null}
				/>
				<small>{m.crew_capabilities_form_name_hint()}</small>
				<TextField label={m.crew_capabilities_form_label()} bind:value={form.label} />
				<TextField label={m.crew_capabilities_form_command()} bind:value={form.command} />
				<label class="area">
					<span>{m.crew_capabilities_form_args()}</span>
					<textarea class="input" rows="3" bind:value={form.args}></textarea>
				</label>
				<label class="area">
					<span>{m.crew_capabilities_form_env()}</span>
					<textarea class="input" rows="2" bind:value={form.env}></textarea>
					<small>{m.crew_capabilities_form_env_hint()}</small>
				</label>
				<label class="area">
					<span>{m.crew_capabilities_form_secrets()}</span>
					<textarea class="input" rows="2" bind:value={form.secrets}></textarea>
					<small>{m.crew_capabilities_form_secrets_hint()}</small>
				</label>
				<label class="area">
					<span>{m.crew_capabilities_form_tools()}</span>
					<textarea class="input" rows="3" bind:value={form.tools}></textarea>
					<small>{m.crew_capabilities_form_tools_hint()}</small>
				</label>
				<label class="every">
					<Switch aria-label={m.crew_capabilities_form_trusted()} bind:checked={form.trustedOutput} />
					<span>{m.crew_capabilities_form_trusted()}</span>
				</label>
				<small>{m.crew_capabilities_form_trusted_hint()}</small>
				<div class="buttons">
					<Button size="sm" variant="ghost" onclick={() => (form = null)}>{m.common_action_cancel()}</Button>
					<Button size="sm" type="submit" disabled={saving || !form.name.trim() || !form.command.trim()}>
						{m.common_action_save()}
					</Button>
				</div>
			</form>
		{/if}
	</Group>
{/if}

<style>
	.every {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding: 13px 16px;
	}
	.area {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
	}
	.area small,
	.form > small {
		color: var(--ca-text-secondary);
	}
	.warn {
		margin: 0;
		padding: 0 16px 10px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.buttons {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
</style>
