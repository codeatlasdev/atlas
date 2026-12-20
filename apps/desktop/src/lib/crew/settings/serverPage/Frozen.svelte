<!--
  The rows of a crew server that does not answer: the last values this computer read, with every control off (a disabled
  fieldset turns off every native and kit control inside it). The page says why, once, above the section.
  Also the rows only the owner changes, for anyone else: off, each with the reason.
-->
<script lang="ts">
	import { setContext, type Snippet } from "svelte";
	import { OWNER_ONLY, type OwnerOnly } from "#lib/settings/ownerOnly.ts";

	// `ownerOnly`: why the owner alone may change what is in here (the person reading is not the owner). Every control is off
	// and every row says why, the same as for a server that does not answer.
	let {
		frozen,
		ownerOnly = null,
		children,
	}: { frozen: boolean; ownerOnly?: string | null; children: Snippet } = $props();

	setContext<OwnerOnly>(OWNER_ONLY, {
		get reason() {
			return ownerOnly;
		},
	});
</script>

<fieldset class="frozen" disabled={frozen || ownerOnly !== null}>{@render children()}</fieldset>

<style>
	.frozen {
		display: flex;
		flex-direction: column;
		gap: 22px;
		min-width: 0;
		margin: 0;
		padding: 0;
		border: 0;
	}
</style>
