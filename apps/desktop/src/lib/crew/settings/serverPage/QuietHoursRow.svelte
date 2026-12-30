<!-- A member's own quiet hours on a crew server: their results wait until the hours end. Not shown to the owner, whose settings are the server's. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Switch, Time, TimeField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import {
		DEFAULT_QUIET,
		loadPrefs,
		savePrefs,
		withQuiet,
		type Prefs,
		type QuietHours,
	} from "#lib/crew/settings/escalation.ts";
	import { appLocale } from "#lib/i18n/locale.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";

	let { hostKey }: { hostKey: string } = $props();

	let prefs = $state<Prefs | null>(null);
	let busy = $state(false);

	onMount(() => {
		loadPrefs(hostKey).then(
			(p) => (prefs = p),
			// A server that does not know `member_prefs` has no members to have settings: nothing to show.
			() => {},
		);
	});

	const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
	const asTime = (hhmm: string) => {
		const [h, min] = hhmm.split(":").map(Number);
		return new Time(h ?? 0, min ?? 0);
	};
	const asText = (t: { hour: number; minute: number }) =>
		`${String(t.hour).padStart(2, "0")}:${String(t.minute).padStart(2, "0")}`;

	async function save(quiet: QuietHours | null) {
		if (!prefs) return;
		busy = true;
		try {
			prefs = await savePrefs(hostKey, withQuiet(prefs.notify, quiet));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}
</script>

{#if prefs && !prefs.owner}
	<Group>
		<Row
			id="crew-quiet-hours"
			label={m.crew_server_page_quiet_label()}
			description={m.crew_server_page_quiet_description()}
			stack
		>
			<Switch
				aria-label={m.crew_server_page_quiet_switch()}
				checked={prefs.quiet !== null}
				disabled={busy}
				onchange={(on) => void save(on ? { ...DEFAULT_QUIET, tz: zone } : null)}
			/>
			{#snippet below()}
				{#if prefs?.quiet}
					{@const q = prefs.quiet}
					<div class="times">
						<TimeField
							size="sm"
							label={m.crew_server_page_quiet_from()}
							locale={appLocale()}
							value={asTime(q.from)}
							disabled={busy}
							onchange={(v) => v && void save({ ...q, from: asText(v) })}
						/>
						<TimeField
							size="sm"
							label={m.crew_server_page_quiet_to()}
							locale={appLocale()}
							value={asTime(q.to)}
							disabled={busy}
							onchange={(v) => v && void save({ ...q, to: asText(v) })}
						/>
					</div>
				{/if}
			{/snippet}
		</Row>
	</Group>
{/if}

<style>
	.times {
		display: flex;
		gap: 12px;
		margin: 4px 0;
	}
</style>
