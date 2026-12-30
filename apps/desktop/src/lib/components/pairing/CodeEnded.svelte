<!-- In the place of a code that too many wrong tries ended: what happened, and one button for a new one. -->
<script lang="ts">
	import { Alert, Button } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	let { onrenew, busy = false }: { onrenew: () => void; busy?: boolean } = $props();
</script>

<div class="ended" data-testid="code-ended">
	<Alert severity="warning" title={m.pairing_ended_tries_title()}>{m.pairing_ended_tries()}</Alert>
	<Button size="sm" onclick={onrenew} loading={busy}>{m.mobile_pair_card_new_code()}</Button>
</div>

<style>
	.ended {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		gap: 10px;
		width: 100%;
	}
</style>
