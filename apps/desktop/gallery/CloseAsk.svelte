<!-- The question before work is ended (#1573), asked by the app's own code. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import { confirmLoss, type Loss } from "#lib/shell/loses.ts";

	let { losses }: { losses: Loss[] } = $props();
	onMount(
		() =>
			void confirmLoss(losses, {
				confirmLabel: m.shell_commands_close_tab(),
				after: m.shell_commands_loss_can_undo({ seconds: 30 }),
			}),
	);
</script>

<p>omp</p>
