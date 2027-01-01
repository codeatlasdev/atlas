<!--
	What can still join this person's Atlas, drawn: another computer, a server that never sleeps, the phone. Each leaves
	once there is one, so a full list never has it under it.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import Art from "#lib/art/Art.svelte";
	import type { SceneName } from "#lib/art/scenes.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { livePhones, parseDevices } from "#lib/crew/access/devices.ts";
	import type { Device } from "#lib/settings/mobile.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { page } from "#lib/place/MyComputers.svelte";
	import { updates } from "#lib/stores/updates.svelte.ts";

	let { servers }: { servers: number } = $props();

	/** `null`: the host did not say, so the phone is not offered. */
	let phones = $state<number | null>();
	onMount(() => {
		void hostCall<{ devices: Device[] }>("mobile_devices")
			.then((r) => (phones = livePhones(parseDevices(r.devices)).length))
			.catch(() => (phones = null));
	});

	/** Everything asked has answered: the cards come together and none moves another. */
	const settled = $derived(
		phones !== undefined &&
			(computers.ready || !!computers.error || computers.hostOld) &&
			crew.servers.length > 0 &&
			crew.servers.every((s) => crew.connOf(s) !== "loading"),
	);

	interface Offer {
		scene: SceneName;
		title: string;
		about: string;
		go: () => void;
	}
	const offers = $derived<Offer[]>([
		...(computers.ready && computers.list.every((c) => c.here)
			? [
					{
						scene: "no-computer" as const,
						title: m.computers_add_mine(),
						about: m.place_grow_computer(),
						go: () => (page.addOpen = true),
					},
				]
			: []),
		...(servers === 0
			? [
					{
						scene: "no-server" as const,
						title: m.place_grow_server_title(),
						about: m.place_grow_server(),
						go: () => crewOnboarding.openAt("connect"),
					},
				]
			: []),
		...(phones === 0
			? [
					{
						scene: "no-phone" as const,
						title: m.place_grow_phone_title(),
						about: m.place_grow_phone(),
						go: () => updates.show("mobile"),
					},
				]
			: []),
	]);
</script>

{#if settled && offers.length}
	<section aria-labelledby="grow-title">
		<h3 id="grow-title">{m.place_grow_title()}</h3>
		<div class="offers">
			{#each offers as o (o.scene)}
				<button type="button" onclick={o.go}>
					<span class="art" aria-hidden="true"><Art scene={o.scene} /></span>
					<b>{o.title}</b>
					<span>{o.about}</span>
				</button>
			{/each}
		</div>
	</section>
{/if}

<style>
	section {
		margin-top: 12px;
	}
	h3 {
		margin: 0 2px 8px;
		font-size: 13px;
		font-weight: 650;
		color: var(--ca-text-primary);
	}
	.offers {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
		gap: 12px;
	}
	button {
		display: flex;
		flex-direction: column;
		gap: 4px;
		min-width: 0;
		padding: 14px 16px 16px;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 14px;
		background: color-mix(in oklab, var(--ca-surface-raised) 72%, transparent);
		font: inherit;
		font-size: 12px;
		line-height: 1.45;
		text-align: left;
		color: var(--ca-text-secondary);
		transition:
			background var(--dur-fast) var(--ease),
			border-color var(--dur-fast) var(--ease);
	}
	button:is(:hover, :focus-visible) {
		border-color: color-mix(in oklab, var(--ca-brand-main) 45%, transparent);
		background: var(--ca-surface-raised);
	}
	b {
		font-size: 13.5px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.art {
		display: grid;
		place-items: center;
		min-height: 120px;
		margin-bottom: 6px;
	}
</style>
