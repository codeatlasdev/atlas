<!-- The digest of one crew server: off, every day or every Monday at a time, a preview of the report, and the digests made. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Switch, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import DigestReport from "#lib/crew/settings/DigestReport.svelte";
	import {
		loadDigestConfig,
		loadHistory,
		loadReport,
		MAIN_ID,
		presetEntry,
		presetOf,
		saveDigestConfig,
		serverHasDigests,
		withMain,
		type DigestConfig,
		type DigestEntryMade,
		type Preset,
		type ValueReport,
	} from "#lib/crew/settings/digest.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import Row from "#lib/settings/Row.svelte";

	let { hostKey }: { hostKey: string } = $props();

	let available = $state(false);
	let config = $state<DigestConfig | null>(null);
	let history = $state<DigestEntryMade[]>([]);
	let preview = $state<ValueReport | null>(null);
	let busy = $state(false);
	let time = $state("08:00");

	const main = $derived(config?.digests.find((d) => d.id === MAIN_ID));
	const current = $derived<Preset | "off">(main ? (presetOf(main.cron)?.preset ?? "off") : "off");
	const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;

	async function refresh() {
		config = await loadDigestConfig(hostKey);
		history = await loadHistory(hostKey);
		const parsed = main ? presetOf(main.cron) : null;
		if (parsed) time = parsed.time;
	}

	onMount(() => {
		void serverHasDigests(hostKey).then(async (has) => {
			available = has;
			if (has) await refresh().catch(() => {});
		});
	});

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const choose = (choice: Preset | "off") =>
		run(async () => {
			if (!config) return;
			const entry = choice === "off" ? null : presetEntry(choice, time, zone);
			config = await saveDigestConfig(hostKey, { digests: withMain(config.digests, entry) });
		});

	const setLookup = (lookup: boolean) =>
		run(async () => {
			config = await saveDigestConfig(hostKey, { lookup });
		});

	const show = (days: number) =>
		run(async () => {
			preview = await loadReport(hostKey, days * 86_400);
		});
</script>

{#if available && config}
	<Row
		id="crew-digest-{hostKey}"
		label={m.crew_digest_label()}
		description={m.crew_digest_description()}
		stack
	>
		<div class="controls">
			<select
				class="input"
				value={current}
				disabled={busy}
				aria-label={m.crew_digest_label()}
				onchange={(e) => void choose((e.currentTarget as HTMLSelectElement).value as Preset | "off")}
			>
				<option value="off">{m.crew_digest_off()}</option>
				<option value="daily">{m.crew_digest_daily()}</option>
				<option value="weekly">{m.crew_digest_weekly()}</option>
			</select>
			<input
				class="input"
				type="time"
				bind:value={time}
				disabled={busy || current === "off"}
				aria-label={m.crew_digest_time()}
				onchange={() => current !== "off" && void choose(current)}
			/>
		</div>
		{#snippet below()}
			{#if config?.error}
				<p class="warn" role="alert">{m.crew_digest_error({ error: config.error })}</p>
			{/if}
			{#if main?.next_fire}
				<p class="note">{m.crew_digest_next({ when: dateTime(main.next_fire * 1000) })}</p>
			{/if}
			<div class="controls">
				<Switch
					aria-label={m.crew_digest_lookup()}
					checked={config?.lookup ?? true}
					onchange={(v) => void setLookup(v)}
				/>
				<span class="note">{m.crew_digest_lookup()}</span>
			</div>
			<div class="controls">
				<Button size="sm" variant="outlined" onclick={() => show(1)} disabled={busy}>
					{m.crew_digest_preview_day()}
				</Button>
				<Button size="sm" variant="outlined" onclick={() => show(7)} disabled={busy}>
					{m.crew_digest_preview_week()}
				</Button>
			</div>
			{#if preview}<DigestReport report={preview} />{/if}
			<h4>{m.crew_digest_history()}</h4>
			{#each history as h (`${h.id}:${h.until}`)}
				{#if h.sent && h.report}
					<DigestReport report={h.report} />
				{:else}
					<p class="note">
						{dateTime(h.until * 1000)}: {m.crew_digest_history_unsent()}
					</p>
				{/if}
			{:else}
				<p class="note">{m.crew_digest_history_empty()}</p>
			{/each}
		{/snippet}
	</Row>
{/if}

<style>
	.controls {
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
		margin: 4px 0;
	}
	.note {
		margin: 4px 0 0;
		font-size: 12px;
		color: var(--ca-color-text-muted, currentColor);
	}
	.warn {
		margin: 4px 0;
		font-size: 12px;
		color: var(--ca-color-danger, currentColor);
	}
	h4 {
		margin: 10px 0 2px;
		font-size: 12px;
	}
</style>
