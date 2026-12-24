<script lang="ts">
	/**
	 * "Send privately" on the error screen: shows exactly what would be sent (Rust's own preview), lets the person
	 * remove parts and add a sentence, and answers with the report's number. Drawn only when this build can send.
	 */
	import { invoke } from "@tauri-apps/api/core";
	import { Button, Checkbox, Dialog, TextArea } from "@codeatlasdev/ui";
	import { Send } from "@lucide/svelte";
	import { onMount } from "svelte";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { draftOf, type Draft, type Part } from "./privateReport.ts";
	import type { ErrorReport } from "./report.ts";

	let { report }: { report: ErrorReport } = $props();

	interface Result {
		status: "sent" | "already_sent" | "not_sent";
		number?: number;
		reason?: string;
		file?: string;
	}

	let available = $state(false);
	let open = $state(false);
	let draft = $state.raw<Draft | null>(null);
	/** What Rust would send for the whole draft: redacted and cut. */
	let shown = $state.raw<(Draft & { version: string; os: string; arch: string; channel: string }) | null>(
		null,
	);
	let removed = $state<string[]>([]);
	let note = $state("");
	let sending = $state(false);
	let result = $state.raw<Result | null>(null);
	let failed = $state("");

	const parts = $derived(shown?.parts ?? []);
	const kept = $derived(parts.filter((p) => !removed.includes(p.id)));

	onMount(async () => {
		available = (await invoke<boolean>("report_available").catch(() => false)) === true;
	});

	const labels: Record<string, () => string> = {
		error: m.private_report_part_error,
		environment: m.private_report_part_environment,
		stack: m.private_report_part_stack,
		app_log: m.private_report_part_app_log,
		stderr_log: m.private_report_part_stderr_log,
		host_log: m.private_report_part_host_log,
		activity: m.private_report_part_activity,
	};
	const label = (p: Part) => labels[p.id]?.() ?? p.id;

	async function show() {
		draft = draftOf(report);
		shown = null;
		removed = [];
		note = "";
		result = null;
		failed = "";
		open = true;
		try {
			shown = await invoke("report_preview", { draft });
		} catch (e) {
			failed = errText(e);
		}
	}

	async function send() {
		if (!shown) return;
		sending = true;
		failed = "";
		try {
			result = await invoke<Result>("report_send", {
				draft: { kind: shown.kind, fingerprint: shown.fingerprint, note, parts: kept },
			});
		} catch (e) {
			failed = errText(e);
		}
		sending = false;
	}

	function outcome(r: Result): string {
		if (r.status === "sent") return m.private_report_sent({ number: r.number ?? 0 });
		if (r.status === "already_sent") return m.private_report_already({ number: r.number ?? 0 });
		const file = r.file ?? "";
		return r.reason === "refused" ? m.private_report_refused({ file }) : m.private_report_offline({ file });
	}
</script>

{#if available}
	<Button size="sm" variant="ghost" onclick={show}>
		{#snippet leading()}<Send size={13} />{/snippet}
		{m.private_report_button()}
	</Button>
	<Dialog
		{open}
		onOpenChange={(o) => (open = o)}
		title={m.private_report_title()}
		description={m.private_report_description()}
		size="md"
	>
		{#if result}
			<p role="status" class="ca-selectable">{outcome(result)}</p>
		{:else if shown}
			<div class="body">
				<TextArea bind:value={note} label={m.private_report_note()} rows={2} maxlength={1000} />
				<!-- i18n-ignore: product name and build facts, as they are sent -->
				<p class="head">
					Atlas {shown.version} ({shown.channel}) · {shown.os}
					{shown.arch} · {shown.fingerprint}
				</p>
				{#each parts as p (p.id)}
					<div class="part">
						<Checkbox
							checked={!removed.includes(p.id)}
							onchange={(on) => (removed = on ? removed.filter((id) => id !== p.id) : [...removed, p.id])}
							label={label(p)}
						/>
						{#if !removed.includes(p.id)}<pre class="ca-selectable">{p.text}</pre>{/if}
					</div>
				{/each}
			</div>
		{/if}
		{#if failed}<p role="alert">{failed}</p>{/if}
		{#snippet actions()}
			<Button variant="ghost" onclick={() => (open = false)}>
				{result ? m.common_action_close() : m.common_action_cancel()}
			</Button>
			{#if !result}
				<Button
					variant="filled"
					disabled={!shown || sending || (!kept.length && !note.trim())}
					onclick={send}
				>
					{m.private_report_send()}
				</Button>
			{/if}
		{/snippet}
	</Dialog>
{/if}

<style>
	.body {
		display: flex;
		flex-direction: column;
		gap: 10px;
		max-height: 55vh;
		overflow: auto;
		min-width: 0;
	}
	.head {
		margin: 0;
		font: 11.5px/1.5 var(--mono);
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.part {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	pre {
		margin: 0;
		padding: 8px 10px;
		max-height: 120px;
		flex: none;
		overflow: auto;
		border-radius: 8px;
		font: 11px/1.5 var(--mono);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		background: color-mix(in oklab, var(--ca-text-primary) 5%, transparent);
		user-select: text;
		-webkit-user-select: text;
	}
</style>
