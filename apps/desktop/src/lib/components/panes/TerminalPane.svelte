<script lang="ts">
	import { toast } from "@codeatlasdev/ui";
	import { listen } from "@tauri-apps/api/event";
	import { reloadNativeSurface } from "#lib/native/surface.ts";
	/** Body of a terminal tab: ended banner, then the GPU terminal or the xterm.js fallback. */
	import { IconButton } from "@codeatlasdev/ui";
	import { RotateCw } from "@lucide/svelte";
	import GpuTerminal from "#lib/components/GpuTerminal.svelte";
	import { errors } from "#lib/errors/errors.svelte.ts";
	import Terminal from "#lib/components/Terminal.svelte";
	import { gpu } from "#lib/stores/gpu.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { restartTab } from "#lib/stores/agentRestart.ts";
	import { useNativeTerminal } from "#lib/components/terminal/openFailure.ts";
	import { openPreview } from "#lib/stores/browser.svelte.ts";
	import PaneNotice from "./PaneNotice.svelte";
	import StuckNotice from "./StuckNotice.svelte";
	import { ws, type Tab } from "#lib/stores/workspace.svelte.ts";
	import { openFile } from "#lib/stores/files.svelte.ts";
	import { fileTarget } from "#lib/termPath.ts";
	import { FileProbe } from "#lib/termPathExists.ts";
	import { host } from "#lib/host.ts";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";

	/** `pty` is set: the caller only renders this for terminals that have one. */
	let { t, pty, active, focused }: { t: Tab; pty: string; active: boolean; focused: boolean } = $props();

	const ended = $derived(ws.ended(t));
	/** Who has not taken what was typed for a while: the program (hostd keeps it), or hostd itself (the app does). */
	let waiting = $state<"program" | "host">();
	$effect(() => {
		const id = pty;
		waiting = undefined;
		const off = listen<{ ev: string; pty?: string; waiting?: boolean; host?: boolean; lost?: boolean }>(
			"host://event",
			(e) => {
				if (e.payload.ev !== "pty_input" || e.payload.pty !== id) return;
				// `lost: false` alone: typing again settles what a restart lost.
				if (e.payload.lost === false) delete ws.ptys[id]?.input_lost;
				else waiting = e.payload.waiting ? (e.payload.host ? "host" : "program") : undefined;
			},
		);
		return () => void off.then((u) => u());
	});
	/** The native view stopped showing what the program writes. */
	let stuck = $state(false);
	/** Who ended it, when the host says it was not the program leaving by itself. */
	const endedLine = $derived.by(() => {
		if (ended === "gone") return m.workbench_term_pane_gone();
		const end = ws.endedBy[pty];
		if (end?.by === "closed") return m.workbench_term_pane_closed();
		if (end?.by === "host_gone") return m.workbench_term_pane_host_gone();
		if (end?.by === "signal") return m.workbench_term_pane_signal({ signal: end.signal ?? "?" });
		return m.workbench_term_pane_ended({ code: ws.exited[pty] ?? "?" });
	});

	async function reloadView() {
		stuck = false;
		await reloadNativeSurface("terminal", t.id).catch((e) => toast.error(errText(e)));
	}
	const onLink = (url: string, external: boolean) => openPreview(t.worktreeId, url, external);
	/** ⌘-click on `path:line:col` in the output: open it in the editor when it is a file of this worktree. */
	const onFile = (token: string) => {
		const root = ws.worktree(t.worktreeId)?.path;
		const hit = root ? fileTarget(token, t.cwd ?? null, root) : null;
		if (!hit) return false;
		openFile(t.worktreeId, hit.path, hit.line, hit.col);
		return true;
	};
	/** ⌘-hover lights a path only when it is an existing file of this worktree (a click needs only the shape). */
	const probe = new FileProbe((abs) => host.fsStat(abs));
	const isFile = (token: string) => {
		const root = ws.worktree(t.worktreeId)?.path;
		return root ? probe.isFile(token, t.cwd ?? null, root) : false;
	};

	async function restart() {
		const error = await restartTab(t.id);
		if (error) toast.error(m.workbench_agent_restart_not_moved({ error }));
	}
</script>

{#if ws.hostDown}
	<!-- The host did not answer: the terminal may well be alive, and Restart would fail the same way. -->
	<PaneNotice>
		<span>{m.workbench_term_pane_host_unreachable()}</span>
		<IconButton
			size="sm"
			variant="ghost"
			aria-label={m.workbench_term_pane_restart_host()}
			title={m.workbench_term_pane_restart_host()}
			onclick={() => errors.restartHost()}
		>
			<RotateCw size={13} />
		</IconButton>
		<span class="hint">{m.workbench_term_pane_restart_host()}</span>
	</PaneNotice>
{:else if ended}
	<PaneNotice>
		<span>{endedLine}</span>
		<!-- A watched terminal is a task's: it ends with the task, there is nothing to start again from here. -->
		{#if !t.watch}
			<IconButton
				size="sm"
				variant="ghost"
				aria-label={m.settings_host_action_restart()}
				title={m.settings_host_action_restart()}
				onclick={restart}
			>
				<RotateCw size={13} />
			</IconButton>
			<span class="hint">{m.settings_host_action_restart()}</span>
		{/if}
	</PaneNotice>
{:else if stuck}
	<StuckNotice onReload={reloadView} />
{:else if waiting}
	<StuckNotice host={waiting === "host"} />
{:else if ws.ptys[pty]?.input_lost}
	<StuckNotice lost />
{:else if ws.ptys[pty]?.login_over && !t.watch}
	<StuckNotice onReopen={restart} />
{/if}
<!-- Not before the host has named it: opening a view on a pty that turns out to be gone only fails. -->
{#if ended !== "gone" && (ws.ptysKnown || pty in ws.ptys)}
	{#key `${pty}:${ws.restored[pty] ?? 0}`}
		{#if useNativeTerminal(gpu, !!ws.worktree(t.worktreeId)?.hostId || (!!t.watch && t.watch.host !== "local"))}
			<GpuTerminal
				tab={t.id}
				{pty}
				visible={active}
				focused={focused && active}
				readonly={ended !== null}
				{onLink}
				{onFile}
				{isFile}
				onStuck={(on) => (stuck = on)}
			/>
		{:else}
			<Terminal {pty} visible={active} focused={focused && active} readonly={ended !== null} {onLink} />
		{/if}
	{/key}
{/if}

<style>
	.hint {
		color: var(--ca-text-secondary);
	}
</style>
