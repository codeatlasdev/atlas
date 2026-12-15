<script lang="ts">
	/**
	 * One paired phone: who it is, whether it is here, what it may do. The phone-level actions (rename, activity,
	 * unpair) sit in the row header; the permissions fold away under a one-line summary.
	 */
	import { Button, Collapsible, Dialog, DropdownMenu, DropdownMenuItem, TextField } from "@codeatlasdev/ui";
	import { Ellipsis, Smartphone } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import { hostCall } from "#lib/host.ts";
	import Row from "#lib/settings/Row.svelte";
	import { deviceTitle, isGenericName, type Device, type Scope } from "#lib/settings/mobile.ts";
	import { access, deviceStatus } from "#lib/settings/mobileText.ts";
	import PhoneActivity from "./PhoneActivity.svelte";
	import PhonePermissions from "./PhonePermissions.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		device,
		now,
		host,
		onreplace,
		anchor,
		onchange,
		onerror,
		ondone,
	}: {
		device: Device;
		now: number;
		/**
		 * The crew server this phone is paired with (`ssh:user@host`). Absent: this computer's own hostd, whose list
		 * keeps its row of buttons. Present: a crew server's list, whose actions fold into a "…" menu.
		 */
		host?: string;
		/** A crew server's menu offers "Replace this phone…": the list starts the pairing. */
		onreplace?: (device: Device) => void;
		/** The search id of the first row of the list. */
		anchor?: string;
		/** Something changed on the computer: read the list again. */
		onchange: () => void | Promise<void>;
		onerror: (message: string) => void;
		ondone: (message: string) => void;
	} = $props();

	const title = $derived(deviceTitle(device));
	const level = $derived(access(device.scopes));
	let showActivity = $state(false);
	let permissionsOpen = $state(false);
	let renaming = $state(false);
	let draft = $state("");
	let unpairing = $state(false);
	let busy = $state(false);

	/** The args of a call to this phone's hostd: routed to the crew server when the row belongs to one. */
	const at = (args: Record<string, unknown>) => (host ? { host, ...args } : args);

	async function run(call: Promise<unknown>, done?: string) {
		busy = true;
		try {
			await call;
			if (done) ondone(done);
		} catch (e) {
			onerror(errText(e));
		} finally {
			busy = false;
		}
		await onchange();
	}

	function openRename() {
		draft = isGenericName(device.name) ? "" : device.name;
		renaming = true;
	}

	async function rename() {
		const name = draft.trim();
		if (!name) return;
		renaming = false;
		await run(hostCall("mobile_rename", at({ node_id: device.node_id, name })));
	}

	async function unpair() {
		unpairing = false;
		await run(
			hostCall("mobile_revoke", at({ node_id: device.node_id })),
			host ? m.crew_access_removed({ title }) : m.mobile_phone_row_unpaired({ title }),
		);
	}

	const setScopes = (scopes: Scope[]) =>
		run(hostCall("mobile_set_scopes", at({ node_id: device.node_id, scopes })));
</script>

<Row id={anchor} label={title} description={deviceStatus(device, now)}>
	{#snippet lead()}
		<span
			class="icon"
			class:on={device.connected}
			title={device.connected ? m.mobile_phone_row_connected_now() : m.mobile_phone_row_not_connected()}
		>
			<Smartphone size={18} />
		</span>
	{/snippet}
	{#if host}
		<DropdownMenu align="end">
			{#snippet triggerChild(props)}
				<Button
					{...props}
					size="sm"
					variant="ghost"
					tone="neutral"
					aria-label={m.crew_access_menu_label({ title })}
				>
					<Ellipsis size={16} />
				</Button>
			{/snippet}
			<DropdownMenuItem onclick={openRename}>{m.common_action_rename()}</DropdownMenuItem>
			<DropdownMenuItem onclick={() => (permissionsOpen = !permissionsOpen)}>
				{m.crew_access_menu_permissions()}
			</DropdownMenuItem>
			<DropdownMenuItem onclick={() => (showActivity = !showActivity)}>
				{m.mobile_phone_row_activity()}
			</DropdownMenuItem>
			{#if onreplace}
				<DropdownMenuItem onclick={() => onreplace(device)}>{m.crew_access_menu_replace()}</DropdownMenuItem>
			{/if}
			<DropdownMenuItem onclick={() => (unpairing = true)}>{m.common_action_remove()}</DropdownMenuItem>
		</DropdownMenu>
	{:else}
		<Button size="sm" variant="ghost" tone="neutral" onclick={openRename}>{m.common_action_rename()}</Button>
		<Button
			size="sm"
			variant="ghost"
			tone="neutral"
			aria-expanded={showActivity}
			onclick={() => (showActivity = !showActivity)}
		>
			{m.mobile_phone_row_activity()}
		</Button>
		<Button size="sm" variant="ghost" tone="neutral" onclick={() => (unpairing = true)}>
			{m.mobile_phone_row_unpair()}
		</Button>
	{/if}
	{#snippet below()}
		<div class="access">
			<span class="level" data-kind={level.kind}>{level.label}</span>
			<span class="detail">{level.detail}</span>
		</div>
		<Collapsible variant="flush" bind:open={permissionsOpen} title={m.mobile_phone_row_edit_permissions()}>
			<PhonePermissions scopes={device.scopes} onchange={setScopes} />
		</Collapsible>
		{#if showActivity}
			<PhoneActivity nodeId={device.node_id} {host} {now} />
		{/if}
	{/snippet}
</Row>

<Dialog
	bind:open={renaming}
	title={m.mobile_phone_row_name_title()}
	description={m.mobile_phone_row_name_description()}
	size="sm"
>
	<form
		onsubmit={(e) => {
			e.preventDefault();
			void rename();
		}}
	>
		<TextField
			label={m.mobile_phone_row_name_label()}
			bind:value={draft}
			placeholder={m.mobile_phone_row_name_placeholder()}
			maxlength={64}
			autofocus
		/>
		<button type="submit" hidden aria-hidden="true"></button>
	</form>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (renaming = false)}>{m.common_action_cancel()}</Button>
		<Button disabled={busy || draft.trim() === ""} onclick={rename}>{m.common_action_save()}</Button>
	{/snippet}
</Dialog>

<Dialog
	bind:open={unpairing}
	title={host ? m.crew_access_remove_title({ title }) : m.mobile_phone_row_unpair_title({ title })}
	description={host ? m.crew_access_remove_body() : m.mobile_phone_row_unpair_body()}
	size="sm"
>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (unpairing = false)}>{m.common_action_cancel()}</Button>
		<Button variant="destructive" disabled={busy} onclick={unpair}>
			{host ? m.common_action_remove() : m.mobile_phone_row_unpair()}
		</Button>
	{/snippet}
</Dialog>

<style>
	.icon {
		position: relative;
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		color: var(--ca-text-secondary);
	}
	.icon.on {
		color: var(--ca-text-primary);
	}
	.icon.on::after {
		content: "";
		position: absolute;
		right: -2px;
		bottom: -2px;
		width: 9px;
		height: 9px;
		border-radius: 50%;
		background: var(--ca-success-main, #30d158);
		box-shadow: 0 0 0 2px var(--ca-surface-raised);
	}
	.access {
		display: flex;
		align-items: baseline;
		gap: 8px;
		flex-wrap: wrap;
		margin-bottom: 4px;
	}
	.level {
		font-size: 11.5px;
		font-weight: 600;
		padding: 2px 8px;
		border-radius: 999px;
		background: var(--ca-surface-sunken);
		color: var(--ca-text-primary);
	}
	.level[data-kind="full"] {
		background: color-mix(in oklab, var(--ca-warning-main, #ff9f0a) 18%, transparent);
	}
	.detail {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
