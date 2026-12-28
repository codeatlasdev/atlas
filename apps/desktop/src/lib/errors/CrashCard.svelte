<script lang="ts">
	/** "Closed unexpectedly last time" (#322): a dismissible card for a crash of an earlier session. */
	import { Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import { copy, crashReport } from "./crashCard.ts";
	import { crashCards } from "./crashCards.svelte.ts";
	import { errors } from "./errors.svelte.ts";

	let card = $derived(crashCards.card);
	let text = $derived(card ? copy(card) : null);

	/** The existing report screen, with the redacted summary and the diagnostics; nothing leaves until "Report issue". */
	async function report() {
		if (!card) return;
		errors.show(await errors.enrich({ ...crashReport(card), version: await errors.version() }));
	}
</script>

{#if card && text}
	{#snippet act()}
		<Button size="sm" variant="glass" onclick={() => crashCards.dismiss()}>
			{m.errors_crash_card_dismiss()}
		</Button>
		<Button size="sm" onclick={report}>{m.errors_crash_card_report()}</Button>
	{/snippet}
	<CornerNotice
		id="crash-card"
		kind="alert"
		tone="warning"
		title={text.title}
		body={text.body}
		actions={act}
		pair
		ondismiss={() => crashCards.dismiss()}
	/>
{/if}
