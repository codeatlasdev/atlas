<!-- A crew server's Devices: this computer and the phones paired with the server, one list. Add a device (the phone
     pairing: QR and one-time code, the phone appears by itself), replace a phone, sign out every phone. -->
<script lang="ts">
	import { onDestroy, untrack } from "svelte";
	import { Button, Dialog, EmptyState, Skeleton, toast } from "@codeatlasdev/ui";
	import { Laptop, Smartphone } from "@lucide/svelte";
	import { usePoll, useNow } from "#lib/clock.svelte.ts";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import PairCard from "#lib/components/mobile/PairCard.svelte";
	import PairHelp from "#lib/components/mobile/PairHelp.svelte";
	import PhoneRow from "#lib/components/mobile/PhoneRow.svelte";
	import { CrewDevices, type DevicesEvent } from "#lib/crew/access/crewDevices.svelte.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { deviceTitle, type Device } from "#lib/settings/mobile.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, name, list: given }: { hostKey: string; name: string; list?: CrewDevices } = $props();

	const onEvent = (e: DevicesEvent) => {
		if (e.kind === "paired") toast.success(m.crew_access_paired({ title: e.title }));
		else if (e.kind === "replaced") toast.success(m.crew_access_replaced({ new: e.title, old: e.old }));
		else toast.error(e.message);
	};
	// Made once per block, never from a prop default (a derivation): see BrowsersRow.
	// svelte-ignore state_referenced_locally
	const list = given ?? new CrewDevices(hostKey, onEvent);
	const clk = useNow(1000);
	const online = $derived(crew.serverOk(hostKey));
	const left = $derived(list.left(clk.now));
	let adding = $state(false);

	// Read when the block opens and again when the server comes back; one that is down is not asked every few seconds.
	$effect(() => {
		void online;
		// `load` reads and writes the list: the effect must depend on `online` alone.
		untrack(() => void list.load());
	});
	// A live code: look every second, so the phone appears the moment it connects. Otherwise every few seconds, so
	// "connected now" and "last seen" stay true.
	usePoll(
		1000,
		() => online && !!list.pairing && left > 0,
		() => void list.load(),
	);
	usePoll(
		5000,
		() => online && !adding,
		() => void list.load(),
	);
	onDestroy(() => list.stopPair());

	// The dialog is the pairing: closing it drops the code and whatever was being replaced.
	$effect(() => {
		if (!adding) untrack(() => list.stopPair());
	});
	// A phone paired: the dialog has done its job.
	$effect(() => {
		if (adding && list.justPaired) adding = false;
	});

	function add() {
		adding = true;
		void list.startPair();
	}

	function replace(d: Device) {
		adding = true;
		void list.startPair(d);
	}

	async function signOutAll() {
		const n = list.phones.length;
		if (
			!(await confirmDialog(m.crew_access_signout_title(), {
				description: m.crew_access_signout_body({ count: n }),
				confirmLabel: m.crew_access_signout_confirm(),
				destructive: true,
			}))
		)
			return;
		const r = await list.signOutAll();
		if (r.failed) toast.error(m.crew_access_signout_partial({ failed: r.failed, count: r.count }));
		else toast.success(m.crew_access_signout_done());
	}
</script>

<Group title={m.crew_access_devices_title()} description={m.crew_access_devices_description({ name })}>
	<Row
		id="crew-devices-{hostKey}"
		label={m.crew_access_this_computer()}
		description={online ? m.crew_access_this_computer_online() : m.crew_access_this_computer_offline()}
	>
		{#snippet lead()}
			<span class="icon" class:on={online}><Laptop size={18} /></span>
		{/snippet}
	</Row>

	{#if !list.loaded}
		{#each [0, 1] as i (i)}
			<Row label=""><Skeleton variant="rounded" width="100%" height={28} /></Row>
		{/each}
	{:else}
		{#if list.stale && list.readAt}
			<Row label={m.crew_access_last_known({ time: relativeTime(list.readAt, clk.now) })} />
		{:else if list.error && list.readAt === null}
			<Row label={m.crew_access_unreachable()} description={list.error} />
		{/if}
		{#each list.phones as d (d.node_id)}
			<PhoneRow
				device={d}
				now={clk.now}
				host={hostKey}
				onreplace={replace}
				onchange={() => list.load()}
				onerror={(text) => toast.error(text)}
				ondone={(text) => toast.success(text)}
			/>
		{:else}
			{#if !list.error}
				<div data-setting="crew-devices-empty-{hostKey}">
					<EmptyState
						icon={Smartphone}
						title={m.crew_access_empty_title()}
						description={m.crew_access_empty_body()}
					/>
				</div>
			{/if}
		{/each}
	{/if}

	<Row id="crew-devices-actions-{hostKey}" label="">
		<Button size="sm" disabled={!online} onclick={add}>{m.crew_access_add_device()}</Button>
		{#if list.phones.length > 0}
			<Button size="sm" variant="ghost" tone="neutral" disabled={!online} onclick={signOutAll}>
				{m.crew_access_signout_all()}
			</Button>
		{/if}
	</Row>
</Group>

<Dialog
	bind:open={adding}
	title={m.crew_access_add_title({ name })}
	description={m.crew_access_add_description()}
	size="lg"
>
	{#if list.replacing}
		<p class="replacing" role="status">{m.crew_access_replacing({ title: deviceTitle(list.replacing) })}</p>
	{/if}
	<PairCard
		pairing={list.pairing}
		now={clk.now}
		busy={list.starting}
		error={list.startError}
		paired={list.justPaired}
		server
		onstart={() => void list.startPair(list.replacing)}
	/>
	<PairHelp pairing={list.pairing && left > 0 ? list.pairing.p : null} />
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (adding = false)}>{m.common_action_close()}</Button>
	{/snippet}
</Dialog>

<style>
	.icon {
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
	.replacing {
		margin: 0 0 8px;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
</style>
