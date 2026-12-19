<!-- The digest of one crew server: off, every day or every Monday at a time, a preview of the report, and the digests made. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Select, Switch, Time, TimeField, toast } from "@codeatlasdev/ui";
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
	import { appLocale } from "#lib/i18n/locale.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import Row from "#lib/settings/Row.svelte";

	let { hostKey }: { hostKey: string } = $props();

	/** `null` until the server answered whether it sends digests; `false` for a server too old to. */
	let available = $state<boolean | null>(null);
	let loadError = $state("");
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
		serverHasDigests(hostKey).then(
			async (has) => {
				available = has;
				if (has) await refresh().catch((e) => (loadError = errText(e)));
			},
			(e) => {
				available = false;
				loadError = errText(e);
			},
		);
	});

	/** The time field's value: the kit's `Time` of the "HH:MM" the digest keeps. */
	const timeValue = $derived.by(() => {
		const [h, min] = time.split(":").map(Number);
		return new Time(h ?? 8, min ?? 0);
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

{#if available === null}
	<Row id="crew-digest" label={m.crew_digest_label()} description={m.common_state_loading()} />
{:else if !available || !config}
	<Row
		id="crew-digest"
		label={m.crew_digest_label()}
		description={loadError
			? m.crew_server_page_digest_unreadable({ reason: loadError })
			: m.crew_server_page_digest_unsupported()}
	/>
{:else}
	<Row id="crew-digest" label={m.crew_digest_label()} description={m.crew_digest_description()} stack>
		<div class="controls">
			<div class="preset">
				<Select
					size="sm"
					aria-label={m.crew_digest_label()}
					value={current}
					disabled={busy}
					options={[
						{ value: "off", label: m.crew_digest_off() },
						{ value: "daily", label: m.crew_digest_daily() },
						{ value: "weekly", label: m.crew_digest_weekly() },
					]}
					onchange={(v) => void choose(v as Preset | "off")}
				/>
			</div>
			<!-- Off has no time of day: the field is not drawn rather than shown disabled. -->
			{#if current !== "off"}
				<div class="at">
					<TimeField
						size="sm"
						label={m.crew_digest_time()}
						hideLabel
						locale={appLocale()}
						value={timeValue}
						disabled={busy}
						onchange={(v) => {
							if (!v) return;
							time = `${String(v.hour).padStart(2, "0")}:${String(v.minute).padStart(2, "0")}`;
							void choose(current);
						}}
					/>
				</div>
			{/if}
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
	.preset {
		width: 160px;
	}
	.at {
		min-width: 150px;
	}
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
