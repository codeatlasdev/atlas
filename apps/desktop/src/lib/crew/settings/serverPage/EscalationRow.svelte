<!-- Escalation of one crew server: a card or an approval nobody answered goes to the next person, and last to the owner. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, NumberField, Select, SortableList, Switch, toast } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import {
		askable,
		DEFAULT_AFTER_MIN,
		loadEscalation,
		MAX_AFTER_MIN,
		saveEscalation,
		type Escalation,
		type Person,
	} from "#lib/crew/settings/escalation.ts";
	import { hostCall } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import Row from "#lib/settings/Row.svelte";

	let { hostKey }: { hostKey: string } = $props();

	/** `null` until the server answered whether it passes cards on; `false` for a server too old to. */
	let available = $state<boolean | null>(null);
	let loadError = $state("");
	let escalation = $state<Escalation | null>(null);
	let people = $state<Person[]>([]);
	let busy = $state(false);

	const candidates = $derived(askable(people));
	const named = (id: string) => people.find((p) => p.id === id)?.name ?? id;
	/** An escalation passes over a person with no channel: their card is only in Needs you. */
	const skipped = (id: string) => people.find((p) => p.id === id)?.reachable === false;
	const addable = $derived(candidates.filter((p) => !escalation?.order.includes(p.id)));

	onMount(() => {
		hostCall<{ caps?: unknown }>("info", { host: hostKey }).then(
			async ({ caps }) => {
				available = Array.isArray(caps) && caps.includes("crew_channels");
				if (!available) return;
				try {
					({ escalation, people } = await loadEscalation(hostKey));
				} catch (e) {
					loadError = errText(e);
				}
			},
			(e) => {
				available = false;
				loadError = errText(e);
			},
		);
	});

	/** Store `next`; what hostd keeps is shown, and a refusal puts the row back as it was. */
	async function save(next: Escalation | null) {
		const before = escalation;
		escalation = next;
		busy = true;
		try {
			await saveEscalation(hostKey, next);
		} catch (e) {
			escalation = before;
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const setOrder = (order: string[]) => escalation && save({ ...escalation, order });
</script>

{#if available === null}
	<Row
		id="crew-escalation"
		label={m.crew_server_page_escalation_label()}
		description={m.common_state_loading()}
	/>
{:else if !available}
	<Row
		id="crew-escalation"
		label={m.crew_server_page_escalation_label()}
		description={loadError
			? m.crew_server_page_escalation_unreadable({ reason: loadError })
			: m.crew_server_page_escalation_unsupported()}
	/>
{:else if loadError}
	<Row
		id="crew-escalation"
		label={m.crew_server_page_escalation_label()}
		description={m.crew_server_page_escalation_unreadable({ reason: loadError })}
	/>
{:else}
	<Row
		id="crew-escalation"
		label={m.crew_server_page_escalation_label()}
		description={m.crew_server_page_escalation_description()}
		stack
	>
		<Switch
			aria-label={m.crew_server_page_escalation_switch()}
			checked={escalation !== null}
			disabled={busy}
			onchange={(on) => void save(on ? { after_min: DEFAULT_AFTER_MIN, order: [] } : null)}
		/>
		{#snippet below()}
			{#if escalation}
				<div class="form">
					<NumberField
						size="sm"
						value={escalation.after_min}
						min={1}
						max={MAX_AFTER_MIN}
						width="140px"
						label={m.crew_server_page_escalation_minutes()}
						disabled={busy}
						onchange={(v) => {
							if (v !== null && escalation && v !== escalation.after_min)
								void save({ ...escalation, order: escalation.order, after_min: v });
						}}
					/>
				</div>
				{#if escalation.order.length > 0}
					<SortableList
						variant="rows"
						label={m.crew_server_page_escalation_order()}
						items={escalation.order}
						getId={(id) => id}
						getLabel={named}
						onreorder={({ from, to }) => {
							const next = [...(escalation?.order ?? [])];
							const [moved] = next.splice(from, 1);
							next.splice(to, 0, moved);
							void setOrder(next);
						}}
					>
						{#snippet item(id)}
							<div class="person">
								<span class="who">{named(id)}</span>
								{#if skipped(id)}<span class="skipped">{m.crew_server_page_escalation_skipped()}</span>{/if}
								<Button
									size="sm"
									variant="ghost"
									aria-label={m.crew_server_page_escalation_remove({ name: named(id) })}
									disabled={busy}
									onclick={() => void setOrder((escalation?.order ?? []).filter((x) => x !== id))}
								>
									<X size={14} aria-hidden="true" />
								</Button>
							</div>
						{/snippet}
					</SortableList>
				{/if}
				{#if addable.length > 0}
					<div class="add">
						<Select
							size="sm"
							aria-label={m.crew_server_page_escalation_add()}
							placeholder={m.crew_server_page_escalation_add()}
							value=""
							disabled={busy}
							options={addable.map((p) => ({ value: p.id, label: p.name }))}
							onchange={(v) => v && void setOrder([...escalation!.order, v])}
						/>
					</div>
				{:else if candidates.length === 0}
					<p class="note">{m.crew_server_page_escalation_nobody()}</p>
				{/if}
				<p class="note">{m.crew_server_page_escalation_owner_last()}</p>
			{/if}
		{/snippet}
	</Row>
{/if}

<style>
	.form {
		display: flex;
		gap: 8px;
		align-items: center;
		margin: 4px 0;
	}
	.add {
		width: 220px;
		margin: 6px 0;
	}
	.person {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.who {
		flex: 1;
	}
	.skipped {
		font-size: 12px;
		color: var(--ca-color-text-muted, currentColor);
	}
	.note {
		margin: 4px 0 0;
		font-size: 12px;
		color: var(--ca-color-text-muted, currentColor);
	}
</style>
