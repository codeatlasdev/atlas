<!-- What answers in this worktree now, on the empty page of a browser tab: one press opens it there. -->
<script lang="ts">
	import { Globe } from "@lucide/svelte";
	import { errText } from "#lib/api.ts";
	import { clock } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { portUrl } from "#lib/openPort.ts";
	import { portRows, readPorts, type ListeningPort, type PortRow } from "#lib/ports.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	let { worktreeId, onopen }: { worktreeId: string; onopen: (url: string) => void } = $props();

	const READ_EVERY_MS = 5_000;
	const w = $derived(ws.worktree(worktreeId));
	const defs = $derived(store.configs[worktreeId]?.services ?? []);
	let listening = $state.raw<ListeningPort[]>([]);
	let error = $state("");
	const rows = $derived(portRows(listening, defs, store.live[worktreeId]?.services ?? []));

	let reading = false;
	async function read() {
		const at = w;
		if (!at || reading) return;
		reading = true;
		try {
			listening = await readPorts(at);
			error = "";
		} catch (e) {
			error = errText(e);
		} finally {
			reading = false;
		}
	}
	$effect(() => {
		void read();
		return clock.every(READ_EVERY_MS, () => void read());
	});

	async function open(r: PortRow) {
		if (!w) return;
		// On this machine a service answers at its own name; on an SSH host that name is the viewer's machine.
		const named = w.hostId ? undefined : defs.find((d) => d.name === r.service)?.url;
		try {
			onopen(named ?? (await portUrl(w, r.port)));
		} catch (e) {
			error = errText(e);
		}
	}
</script>

{#if error}<p role="alert">{m.workbench_browser_ports_failed({ error })}</p>{/if}
{#if rows.length}
	<section aria-labelledby="ports-{worktreeId}">
		<h3 id="ports-{worktreeId}">{m.workbench_browser_ports_title()}</h3>
		<ul>
			{#each rows as r (r.port)}
				<li>
					<button type="button" onclick={() => void open(r)}>
						<Globe size={14} />
						<span class="name">{r.service ?? `localhost:${r.port}`}</span>
						<span class="about">{r.service ? `:${r.port}` : r.process}</span>
					</button>
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	section {
		width: min(360px, 100%);
		margin-top: 16px;
		text-align: start;
	}
	h3 {
		margin: 0 0 4px;
		padding: 0 12px;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	button {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-height: 36px;
		padding: 0 12px;
		border: 0;
		border-radius: 10px;
		background: none;
		color: var(--ca-text-secondary);
		font: inherit;
		font-size: 13px;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	.name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		text-align: start;
		color: var(--ca-text-primary);
	}
	.about {
		font-size: 12px;
		font-variant-numeric: tabular-nums;
	}
	p {
		margin: 8px 0 0;
		font-size: 12px;
	}
</style>
