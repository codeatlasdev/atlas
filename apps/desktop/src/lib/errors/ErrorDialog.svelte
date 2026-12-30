<!-- What "Details" of an error toast opens: loaded the first time it is asked for. -->
<script lang="ts">
	import { Dialog } from "@codeatlasdev/ui";
	import Lazy from "#lib/components/Lazy.svelte";
	import { errors } from "./errors.svelte.ts";
	import { headline } from "./report.ts";
	import { m } from "#lib/i18n/m.ts";
</script>

<Dialog
	open={!!errors.current}
	onOpenChange={(o) => !o && (errors.current = null)}
	title={m.errors_toasts_dialog_title()}
	size="md"
>
	{#if errors.current}
		<Lazy
			load={() => import("./ErrorPanel.svelte")}
			props={{
				report: errors.current,
				variant: "dialog" as const,
				title: headline(errors.current).title,
				hint: headline(errors.current).hint,
				close: () => (errors.current = null),
				closeLabel: m.common_action_close(),
			}}
		/>
	{/if}
</Dialog>
