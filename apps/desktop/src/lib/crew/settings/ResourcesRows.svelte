<!-- CPU, disk and heavy-job limits of one crew server and of each of its crewmates (cap `crew_resources`, #710). -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import Row from "#lib/settings/Row.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { formatBytes } from "#lib/viewers/kind.ts";
	import { m } from "#lib/i18n/m.ts";
	import {
		bpsToMb,
		coresToPct,
		holdFromText,
		isOneUser,
		loadCrewmateResources,
		loadServerResources,
		mbToBps,
		pctToCores,
		saveCrewmateLimits,
		saveServerResources,
		slowedPercent,
		type CrewmateResources,
		type Patch,
		type ServerResources,
		type Source,
	} from "#lib/crew/settings/resources.ts";

	let { hostKey }: { hostKey: string } = $props();

	/** `null` until read, and for a server without the capability: nothing is shown then. */
	let server = $state<ServerResources | null>(null);
	let saving = $state(false);
	let cpu = $state("");
	let ioRead = $state("");
	let ioWrite = $state("");
	let hold = $state("");
	/** The text of the heavy-jobs box as the server holds it: Save is for a change from it. */
	let savedHold = $state("");
	let perCrewmate = $state<Record<string, CrewmateResources>>({});
	let open = $state<string | null>(null);
	let draft = $state({ cpu: "", ioRead: "", ioWrite: "", hold: "" });

	const crewmates = $derived(crew.servers.find((h) => h.key === hostKey)?.crewmates ?? []);

	function fill(s: ServerResources) {
		server = s;
		cpu = pctToCores(s.defaults.agent_cpu_max_pct);
		ioRead = bpsToMb(s.defaults.agent_io_read_bps_max);
		ioWrite = bpsToMb(s.defaults.agent_io_write_bps_max);
		hold =
			s.defaults.agent_heavy_hold_minutes === undefined ? "" : String(s.defaults.agent_heavy_hold_minutes);
		savedHold = hold;
	}

	onMount(() => {
		void loadServerResources(hostKey)
			.then((s) => s && fill(s))
			.catch(() => {});
	});

	function sourceWord(s: Source): string {
		switch (s) {
			case "crewmate":
				return m.crew_resources_source_crewmate();
			case "group":
				return m.crew_resources_source_group();
			case "server":
				return m.crew_resources_source_server();
			default:
				return m.crew_resources_source_built_in();
		}
	}

	/** Why a kind of limit is not there, in the app's words; hostd's own sentence follows for the person who must fix it. */
	function unavailableText(reason: string | undefined): string {
		if (isOneUser(reason)) {
			return hostKey === ""
				? m.crew_resources_unavailable_computer()
				: m.crew_resources_unavailable_one_user();
		}
		const why =
			hostKey === "" ? m.crew_resources_unavailable_computer() : m.crew_resources_unavailable_server();
		return reason ? `${why} ${m.crew_resources_unavailable_detail({ reason })}` : why;
	}

	async function saveServer() {
		const pct = coresToPct(cpu);
		const read = mbToBps(ioRead);
		const write = mbToBps(ioWrite);
		const minutes = holdFromText(hold);
		if (pct === null || read === null || write === null || minutes === null) {
			toast.error(m.crew_resources_invalid());
			return;
		}
		saving = true;
		try {
			const patch: Patch = { heavy_hold_minutes: minutes };
			if (server?.applies.cpu.available) patch.cpu_max_pct = pct;
			if (server?.applies.io.available) {
				patch.io_read_bps_max = read;
				patch.io_write_bps_max = write;
			}
			fill(await saveServerResources(hostKey, patch));
		} catch (e) {
			toast.error(errText(e));
		} finally {
			saving = false;
		}
	}

	async function toggle(id: string) {
		if (open === id) {
			open = null;
			return;
		}
		open = id;
		try {
			const r = await loadCrewmateResources(hostKey, id);
			perCrewmate = { ...perCrewmate, [id]: r };
			const own = (s?: { value: number; source: Source }) => (s?.source === "crewmate" ? s.value : undefined);
			draft = {
				cpu: pctToCores(own(r.limits.cpu_max_pct)),
				ioRead: bpsToMb(own(r.limits.io_read_bps_max)),
				ioWrite: bpsToMb(own(r.limits.io_write_bps_max)),
				hold:
					r.limits.heavy_hold_minutes.source === "crewmate" ? String(r.limits.heavy_hold_minutes.value) : "",
			};
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function saveCrewmate(id: string) {
		const pct = coresToPct(draft.cpu);
		const read = mbToBps(draft.ioRead);
		const write = mbToBps(draft.ioWrite);
		const minutes = holdFromText(draft.hold);
		if (pct === null || read === null || write === null || minutes === null) {
			toast.error(m.crew_resources_invalid());
			return;
		}
		saving = true;
		try {
			const a = perCrewmate[id]?.applies;
			const patch: Patch = { heavy_hold_minutes: minutes };
			if (a?.cpu.available) patch.cpu_max_pct = pct;
			if (a?.io.available) {
				patch.io_read_bps_max = read;
				patch.io_write_bps_max = write;
			}
			await saveCrewmateLimits(hostKey, id, patch);
			perCrewmate = { ...perCrewmate, [id]: await loadCrewmateResources(hostKey, id) };
		} catch (e) {
			toast.error(errText(e));
		} finally {
			saving = false;
		}
	}
</script>

{#if server}
	<Row
		id="crew-resources-cpu"
		label={m.crew_resources_cpu_label()}
		description={server.applies.cpu.available
			? m.crew_resources_cpu_hint()
			: unavailableText(server.applies.cpu.reason)}
	>
		{#if server.applies.cpu.available}
			<span class="unit">
				<input class="input" inputmode="decimal" bind:value={cpu} aria-label={m.crew_resources_cpu_label()} />
				{m.crew_resources_unit_cores()}
			</span>
		{/if}
	</Row>
	<Row
		id="crew-resources-io"
		label={m.crew_resources_io_label()}
		description={server.applies.io.available
			? m.crew_resources_io_hint()
			: unavailableText(server.applies.io.reason)}
	>
		{#if server.applies.io.available}
			<span class="unit">
				<input
					class="input"
					inputmode="decimal"
					bind:value={ioRead}
					aria-label={m.crew_resources_io_read()}
				/>
				{m.crew_resources_io_read()}
			</span>
			<span class="unit">
				<input
					class="input"
					inputmode="decimal"
					bind:value={ioWrite}
					aria-label={m.crew_resources_io_write()}
				/>
				{m.crew_resources_io_write()}
			</span>
		{/if}
	</Row>
	<Row
		id="crew-resources-heavy"
		label={m.crew_resources_heavy_label()}
		description={m.crew_resources_heavy_hint({ minutes: server.heavy_hold_minutes.value })}
	>
		<span class="inline">
			<span class="unit">
				<input
					class="input"
					inputmode="numeric"
					placeholder={String(server.heavy_hold_minutes.value)}
					bind:value={hold}
					aria-label={m.crew_resources_heavy_label()}
				/>
				{m.crew_resources_unit_minutes()}
			</span>
			<Button
				size="sm"
				variant="ghost"
				disabled={saving || hold.trim() === savedHold}
				onclick={() => void saveServer()}
			>
				{m.common_action_save()}
			</Button>
		</span>
	</Row>

	{#each crewmates as c (c.id)}
		{@const r = perCrewmate[c.id]}
		<Row id="crew-resources-crewmate-{c.id}" label={c.name} description={m.crew_resources_crewmate_hint()}>
			<Button size="sm" variant="ghost" onclick={() => void toggle(c.id)}>
				{open === c.id ? m.crew_resources_hide() : m.crew_resources_show()}
			</Button>
		</Row>
		{#if open === c.id && r}
			<Row id="crew-resources-detail-{c.id}" label={m.crew_resources_effective()} stack>
				<ul class="facts">
					<li>
						{m.crew_resources_cpu_label()}:
						{#if !r.applies.cpu.available}
							{unavailableText(r.applies.cpu.reason)}
						{:else if r.limits.cpu_max_pct}
							{m.crew_resources_cores_from({
								cores: pctToCores(r.limits.cpu_max_pct.value),
								source: sourceWord(r.limits.cpu_max_pct.source),
							})}
						{:else}
							{m.crew_resources_no_cap()}
						{/if}
					</li>
					<li>
						{m.crew_resources_io_label()}:
						{#if !r.applies.io.available}
							{unavailableText(r.applies.io.reason)}
						{:else}
							{r.limits.io_read_bps_max
								? m.crew_resources_mb_from({
										mb: bpsToMb(r.limits.io_read_bps_max.value),
										source: sourceWord(r.limits.io_read_bps_max.source),
									})
								: m.crew_resources_no_cap()}
							/
							{r.limits.io_write_bps_max
								? m.crew_resources_mb_from({
										mb: bpsToMb(r.limits.io_write_bps_max.value),
										source: sourceWord(r.limits.io_write_bps_max.source),
									})
								: m.crew_resources_no_cap()}
						{/if}
					</li>
					<li>
						{m.crew_resources_heavy_label()}:
						{r.limits.heavy_hold_minutes.value === 0
							? m.crew_resources_no_limit()
							: m.crew_resources_minutes_from({
									minutes: r.limits.heavy_hold_minutes.value,
									source: sourceWord(r.limits.heavy_hold_minutes.source),
								})}
					</li>
					{#if r.now}
						<li>
							{m.crew_resources_used({
								cpu: Math.round(r.now.cpu_usage_s),
								peak: formatBytes(r.now.memory_peak),
								read: formatBytes(r.now.io.reduce((a, d) => a + d.read_bytes, 0)),
								written: formatBytes(r.now.io.reduce((a, d) => a + d.write_bytes, 0)),
							})}
							{#if r.now.throttled_share > 0}
								{m.crew_resources_slowed({ pct: slowedPercent(r.now.throttled_share) })}
							{/if}
						</li>
					{/if}
				</ul>
			</Row>
			<Row
				id="crew-resources-edit-{c.id}"
				label={m.crew_resources_own()}
				description={m.crew_resources_own_hint()}
				stack
			>
				<div class="edit">
					{#if r.applies.cpu.available}
						<label class="unit">
							<input class="input" inputmode="decimal" bind:value={draft.cpu} />
							{m.crew_resources_unit_cores()}
						</label>
					{/if}
					{#if r.applies.io.available}
						<label class="unit">
							<input class="input" inputmode="decimal" bind:value={draft.ioRead} />
							{m.crew_resources_io_read()}
						</label>
						<label class="unit">
							<input class="input" inputmode="decimal" bind:value={draft.ioWrite} />
							{m.crew_resources_io_write()}
						</label>
					{/if}
					<label class="unit">
						<input class="input" inputmode="numeric" bind:value={draft.hold} />
						{m.crew_resources_unit_minutes()}
					</label>
					<Button size="sm" variant="ghost" disabled={saving} onclick={() => void saveCrewmate(c.id)}>
						{m.common_action_save()}
					</Button>
				</div>
			</Row>
		{/if}
	{/each}
{/if}

<style>
	/* The box, its unit and Save share one baseline. */
	.inline {
		display: inline-flex;
		align-items: baseline;
		gap: 8px;
	}
	.inline .unit {
		align-items: baseline;
		margin-right: 0;
	}
	.unit {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin-right: 8px;
	}
	.unit .input {
		width: 72px;
	}
	.facts {
		margin: 0;
		padding-left: 16px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.edit {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
	}
	.input {
		font: inherit;
		font-size: 12px;
		padding: 4px 8px;
		border-radius: 6px;
		border: 1px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
	}
</style>
