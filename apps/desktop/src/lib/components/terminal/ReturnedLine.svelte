<script lang="ts">
	/**
	 * One line per place after a reboot or a crash: how many terminals came back and what can go on, with the commands
	 * that would run shown in full above the one action.
	 */
	import { Button, IconButton } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import { host } from "#lib/host.ts";
	import { m } from "#lib/i18n/m.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { returnedIn } from "./returned.ts";

	let { worktreeId }: { worktreeId: string } = $props();

	const all = $derived(returnedIn(ws.tabsIn(worktreeId), ws.ptys));
	const can = $derived(all.filter((r) => r.how !== "none"));
	let busy = $state(false);

	async function act(resume: boolean) {
		busy = true;
		try {
			for (const r of all) {
				try {
					if (resume && r.how === "run") await host.ptyResume(r.pty);
					else if (resume && r.how === "session") {
						const { restartTab } = await import("#lib/stores/agentRestart.ts");
						await restartTab(r.tab.id);
					} else await host.ptyResume(r.pty, true);
				} catch (e) {
					ws.fail(e);
				}
			}
		} finally {
			await ws.syncPtys();
			busy = false;
		}
	}
</script>

{#if all.length}
	<section class="returned" aria-label={m.workbench_term_returned_label()}>
		<div class="row">
			<p class="what" role="status">
				<b>{m.workbench_term_returned_terminals({ count: all.length })}</b>
				{#if can.length}<span>{m.workbench_term_returned_go_on({ count: can.length })}</span>{/if}
			</p>
			{#if can.length}
				<Button size="sm" variant="filled" disabled={busy} onclick={() => act(true)}>
					{m.workbench_term_returned_resume({ count: can.length })}
				</Button>
			{/if}
			<IconButton
				size="sm"
				variant="ghost"
				disabled={busy}
				aria-label={m.workbench_term_returned_dismiss()}
				title={m.workbench_term_returned_dismiss()}
				onclick={() => act(false)}
			>
				<X size={13} />
			</IconButton>
		</div>
		{#if can.length}
			<ul>
				{#each can as r (r.tab.id)}
					<li>
						<span class="tab">{r.tab.label}</span>
						{#if r.line}<code>{r.line}</code>{:else}<span>{m.workbench_term_returned_session()}</span>{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if can.length}<p>{m.workbench_term_returned_ask()}</p>{/if}
		<p>{m.workbench_term_returned_lost()}</p>
	</section>
{/if}

<style>
	.returned {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 8px 12px;
		font-size: 12px;
		color: var(--ca-text-secondary);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	p,
	ul {
		margin: 0;
		padding: 0;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.what {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-wrap: wrap;
		column-gap: 8px;
	}
	.what b {
		color: var(--ca-text-primary);
		font-weight: 600;
	}
	ul {
		list-style: none;
		display: grid;
		grid-template-columns: minmax(0, max-content) minmax(0, 1fr);
		column-gap: 8px;
		max-height: 132px;
		overflow: auto;
	}
	li {
		display: contents;
		line-height: 1.6;
	}
	.tab {
		max-width: 160px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	code {
		min-width: 0;
		/* In full: what will run is never cut. */
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		color: var(--ca-text-primary);
	}
</style>
