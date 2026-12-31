<script lang="ts">
	import { usePoll, useNow } from "#lib/clock.svelte.ts";
	import { Button, Popover, Spinner, toast } from "@codeatlasdev/ui";
	import { Check, CircleAlert, Download, Info, RotateCw } from "@lucide/svelte";
	import { listen } from "@tauri-apps/api/event";
	import { onMount } from "svelte";
	import { api, errText, type SetupConfig, type SetupStatus } from "#lib/api.ts";
	import { css, parseAnsi } from "#lib/ansi.ts";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import VirtualList from "./VirtualList.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { id, setup }: { id: string; setup: SetupConfig } = $props();

	/** While a run is in flight the log grows on disk only: re-read it this often. */
	const POLL_MS = 1000;
	/** Lines of live output shown while running or after a failure. */
	const TAIL = 6;

	let info = $state<SetupStatus | null>(null);
	let full = $state(false);
	let starting = $state(false);
	const clk = useNow(15_000);

	let st = $derived(info?.status ?? null);
	let running = $derived(starting || st?.state === "running");
	let failed = $derived(!running && st?.state === "failed");
	let lines = $derived(info?.output ? info.output.split("\n") : []);
	// Expanded on its own when it needs attention; the full output is opt-in otherwise.
	let showLines = $derived(full ? lines : running || failed ? lines.slice(-TAIL) : []);

	let schedule = $derived(
		setup.when === "always" ? m.onboarding_setup_row_runs_always() : m.onboarding_setup_row_runs_on_change(),
	);
	let origin = $derived(
		setup.auto ? m.onboarding_setup_row_origin_detected() : m.onboarding_setup_row_origin_config(),
	);

	async function refresh() {
		try {
			info = await api.setupStatus(id);
		} catch (e) {
			toast.error(errText(e));
		}
	}

	async function run() {
		starting = true;
		try {
			const res = await api.setupRun(id);
			if (!res.ok) {
				const reason = res.reason ?? m.onboarding_setup_row_unknown_error();
				// The strip (and so the run button) only exists while there is a command.
				toast.error(m.onboarding_setup_row_failed_toast({ command: setup.command ?? "", reason }), 8000);
			} else
				toast.success(
					res.skipped ? m.onboarding_setup_row_nothing_to_run() : m.onboarding_setup_row_installed(),
				);
		} catch (e) {
			toast.error(errText(e), 8000);
		} finally {
			starting = false;
			await refresh();
		}
	}

	/** `3 min ago` from a unix-seconds timestamp. */
	const ago = (secs: number) => relativeTime(secs * 1000, clk.now);

	// Re-read when the project changes or `projects://setup` fires; tick the clock for "x ago".
	$effect(() => {
		void id;
		refresh();
	});

	// Live tail: poll the log while it runs (the stack's own start also runs setup).
	usePoll(
		POLL_MS,
		() => running,
		() => void refresh(),
	);

	onMount(() => {
		const off = listen<string>("projects://setup", (e) => e.payload === id && refresh());
		return () => {
			off.then((f) => f());
		};
	});
</script>

{#snippet ansi(l: string)}{#each parseAnsi(l) as r, j (j)}<span style={css(r.style)}>
			{r.text}
		</span>{/each}{/snippet}

{#if setup.command}
	<div class="strip" class:running class:failed data-setup={running ? "running" : (st?.state ?? "never")}>
		<div class="head">
			<span class="ico">
				{#if running}<Spinner size={13} />{:else if failed}<CircleAlert size={14} />{:else if st}<Check
						size={14}
					/>{:else}<Download size={13} />{/if}
			</span>
			<span class="title">{m.onboarding_setup_row_setup()}</span>
			<code class="cmd mono" title={setup.command}>{setup.command}</code>
			<Popover side="bottom">
				{#snippet triggerChild(props)}
					<button {...props} class="info" aria-label={m.onboarding_setup_row_schedule_label({ schedule })}>
						<Info size={12} />
					</button>
				{/snippet}
				<p class="when">{schedule} {origin}</p>
			</Popover>
			<span class="state">
				<!-- The dot travels with the state: left behind when the row wraps, it dangled after the info button. -->
				<span class="sep">·</span>
				{#if running}{m.onboarding_setup_row_running()}{:else if failed}{m.onboarding_setup_row_failed({
						when: ago(st?.finished_at ?? st?.started_at ?? 0),
					})}{:else if st}{m.onboarding_setup_row_ran_ok({
						when: ago(st.finished_at ?? st.started_at),
					})}{:else}{m.onboarding_setup_row_not_run_yet()}{/if}
			</span>
			<span class="grow"></span>
			{#if lines.length && !running && !failed}
				<button class="link" aria-expanded={full} onclick={() => (full = !full)}>
					{full ? m.onboarding_setup_row_hide_output() : m.onboarding_setup_row_view_output()}
				</button>
			{:else if lines.length && (running || failed)}
				<button class="link" aria-expanded={full} onclick={() => (full = !full)}>
					{full ? m.onboarding_setup_row_less() : m.onboarding_setup_row_full_output()}
				</button>
			{/if}
			{#if failed}
				<Button size="sm" onclick={run}>
					{#snippet leading()}<RotateCw size={13} />{/snippet}
					{m.common_action_retry()}
				</Button>
			{:else}
				<button class="link" disabled={running} onclick={run}>
					{st ? m.onboarding_setup_row_run_again() : m.onboarding_setup_row_run_now()}
				</button>
			{/if}
		</div>
		{#if failed && st?.reason}<div class="reason">{st.reason}</div>{/if}
		{#if full && lines.length}
			<VirtualList
				class="setup-out mono"
				items={lines}
				key={(_, i) => String(i)}
				estimate={17}
				stickBottom={running}
			>
				{#snippet item(l)}
					<div class="ln">{@render ansi(l)}</div>
				{/snippet}
			</VirtualList>
		{:else if showLines.length}
			<pre class="out mono tail">{#each showLines as l, i (i)}{@render ansi(l)}{"\n"}{/each}</pre>
		{/if}
	</div>
{/if}

<style>
	.strip {
		border-radius: 10px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised);
		padding: 0 12px;
		transition:
			border-color 160ms ease-out,
			background 160ms ease-out;
	}
	.strip.running {
		border-color: color-mix(in oklab, var(--ca-semantic-warning) 45%, transparent);
		padding-bottom: 8px;
	}
	.strip.failed {
		border-color: color-mix(in oklab, var(--ca-semantic-error) 55%, transparent);
		background: color-mix(in oklab, var(--ca-semantic-error) 7%, var(--ca-surface-raised));
		padding-bottom: 8px;
	}
	/* Wraps: in a narrow Panel the command shrank to nothing and "Run now" left the strip. */
	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px 8px;
		min-height: 34px;
		min-width: 0;
		font-size: 12px;
	}
	.ico {
		display: inline-flex;
		color: var(--ca-semantic-success);
		flex: none;
	}
	.running .ico {
		color: var(--ca-semantic-warning);
	}
	.failed .ico {
		color: var(--ca-semantic-error);
	}
	.title {
		font-weight: 650;
		flex: none;
	}
	.cmd {
		/* The code font sits higher in its line than the words beside it. */
		translate: 0 1px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}
	.info {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 18px;
		height: 18px;
		border: 0;
		padding: 0;
		border-radius: 5px;
		background: none;
		color: var(--ca-text-secondary);
		flex: none;
	}
	.when {
		margin: 0;
		max-width: 260px;
		font-size: 12px;
	}
	.info:hover {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.sep {
		color: var(--ca-text-disabled);
		margin-right: 4px;
	}
	.state {
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.failed .state {
		color: var(--ca-semantic-error);
		font-weight: 600;
	}
	.running .state {
		color: var(--ca-semantic-warning);
	}
	.grow {
		flex: 1;
	}
	.link {
		border: 0;
		padding: 2px 4px;
		border-radius: 5px;
		background: none;
		font: inherit;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.link:hover:not(:disabled) {
		color: var(--ca-text-primary);
		background: var(--ca-action-hover);
	}
	.link:disabled {
		color: var(--ca-text-disabled);
	}
	.reason {
		font-size: 12px;
		font-weight: 550;
		color: var(--ca-semantic-error);
		padding: 0 0 6px 21px;
		word-break: break-word;
	}
	.out,
	:global(.vl.setup-out) {
		margin: 0;
		padding: 8px 10px;
		max-height: 260px;
		overflow: auto;
		font-size: 11.5px;
		line-height: 1.45;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		white-space: pre-wrap;
		word-break: break-all;
	}
	.out.tail {
		max-height: 130px;
	}
	.ln {
		white-space: pre-wrap;
		word-break: break-all;
		min-height: 1.45em;
	}
	.strip:not(.running):not(.failed) .out,
	.strip:not(.running):not(.failed) :global(.vl.setup-out) {
		margin-bottom: 8px;
	}
</style>
