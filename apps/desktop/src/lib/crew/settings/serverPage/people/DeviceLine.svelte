<!-- One device of a person (a phone, an Atlas Desktop paired over iroh): where it is, when it was last here, and Revoke device. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { Laptop, Smartphone } from "@lucide/svelte";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import type { PersonDevice } from "#lib/crew/people/people.ts";
	import { deviceTitle } from "#lib/settings/mobile.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		device,
		now,
		canRevoke,
		busy,
		onrevoke,
	}: {
		device: PersonDevice;
		now: number;
		/** The asker may give this device back (the owner: any; a member: their own). */
		canRevoke: boolean;
		busy: boolean;
		onrevoke: (d: PersonDevice) => void;
	} = $props();

	const title = $derived(deviceTitle(device));
	const desktop = $derived(device.kind === "desktop");
	const seen = $derived(
		device.connected
			? m.crew_people_device_connected()
			: device.last_seen !== undefined
				? m.crew_people_device_seen({ time: relativeTime(device.last_seen * 1000, now) })
				: m.crew_people_device_never(),
	);
</script>

<li class="device">
	<span class="icon" aria-hidden="true">
		{#if desktop}<Laptop size={15} />{:else}<Smartphone size={15} />{/if}
	</span>
	<span class="text">
		<span class="name">{title}</span>
		<span class="meta">
			{desktop ? m.crew_people_device_desktop() : m.crew_people_device_phone()} · {seen}
		</span>
	</span>
	{#if canRevoke}
		<Button
			size="sm"
			variant="ghost"
			tone="danger"
			disabled={busy}
			aria-label={m.crew_people_device_revoke_named({ name: title })}
			onclick={() => onrevoke(device)}
		>
			{m.crew_people_device_revoke()}
		</Button>
	{/if}
</li>

<style>
	.device {
		display: flex;
		align-items: center;
		gap: 10px;
		min-width: 0;
		min-height: 32px;
	}
	.icon {
		flex: none;
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		border-radius: 7px;
		background: var(--ca-surface-sunken);
		color: var(--ca-text-secondary);
	}
	.text {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.name {
		font-size: 12.5px;
		font-weight: 550;
		color: var(--ca-text-primary);
		overflow-wrap: anywhere;
	}
	.meta {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
