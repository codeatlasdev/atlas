<!-- `Run on` as a submenu of a menu that starts work. -->
<script lang="ts">
	import { DropdownMenuLabel, DropdownMenuSub, DropdownMenuSubTrigger } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import ComputerMark from "./ComputerMark.svelte";
	import RunOnItems from "./RunOnItems.svelte";
	import { useRunOn } from "./useRunOn.svelte.ts";

	let { projectId, there }: { projectId: string; there: { project?: string; target?: string | undefined } } =
		$props();

	const run = useRunOn(() => projectId);
	$effect(() => {
		there.project = projectId;
		there.target = run.target;
	});

	const chosen = $derived(run.r?.chosen?.computer);
</script>

{#if run.r}
	<DropdownMenuSub>
		{#snippet trigger()}
			<DropdownMenuSubTrigger>
				{#snippet icon()}<ComputerMark link={chosen?.link ?? "away"} size="sm" />{/snippet}
				{m.computers_run_on_name({
					name: !chosen ? m.computers_run_choose() : chosen.here ? m.computers_this_one() : chosen.name,
				})}
			</DropdownMenuSubTrigger>
		{/snippet}
		<RunOnItems r={run.r} {projectId} />
	</DropdownMenuSub>
	{#if run.problem}<DropdownMenuLabel>{run.problem}</DropdownMenuLabel>{/if}
{/if}
