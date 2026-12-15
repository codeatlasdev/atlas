<script lang="ts">
	/**
	 * ThreadSkeleton: the shape of a conversation (your message, then the crewmate's reply beside its face) drawn while a
	 * thread loads, whether its code (`CrewmateView`'s Lazy) or its tasks (`ChatThread`) are still on the way, so the
	 * thread never shows blank and never changes shape when the tasks arrive.
	 */
	import { Skeleton } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
</script>

<div class="loading" aria-busy="true" role="status" aria-label={m.crew_conv_thread_loading()}>
	{#each [{ out: "38%", lines: ["72%", "54%"] }, { out: "26%", lines: ["64%"] }] as turn, i (i)}
		<div class="sk-out"><Skeleton variant="rounded" height={34} width={turn.out} /></div>
		<div class="sk-in">
			<Skeleton variant="circular" width={30} height={30} />
			<div class="sk-lines">
				{#each turn.lines as w, j (j)}<Skeleton variant="rounded" height={16} width={w} />{/each}
			</div>
		</div>
	{/each}
</div>

<style>
	.loading {
		display: flex;
		flex-direction: column;
		gap: 14px;
		padding: 16px 0;
	}
	.sk-out {
		display: flex;
		justify-content: flex-end;
	}
	.sk-in {
		display: flex;
		align-items: flex-start;
		gap: 10px;
	}
	.sk-lines {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
</style>
