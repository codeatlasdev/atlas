<!--
	Every session of every engine, from any chat: what is open now, then the newest, found by a word. Arrows move, Enter
	opens (an empty chat gives its place), with the primary key it opens beside; Escape closes.
-->
<script lang="ts">
	import { Popover, SegmentedControl } from "@codeatlasdev/ui";
	import { History } from "@lucide/svelte";
	import { tick, untrack } from "svelte";
	import { errText } from "#lib/api.ts";
	import { clock } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, normalize, strokesOf } from "#lib/keys.ts";
	import { ownsKey } from "#lib/chat/ownKey.ts";
	import SessionRow from "./SessionRow.svelte";
	import {
		byWhen,
		foldersOf,
		goSession,
		keyOf,
		listSessions,
		usable,
		type From,
		type Scope,
		type Session,
		type Sessions,
		type When,
	} from "./sessions.ts";

	let {
		from,
		self,
		open = $bindable(false),
	}: {
		from: From;
		/** The conversation the list is opened from: no row goes to where the person is. */
		self: string;
		open?: boolean;
	} = $props();

	const SHORTCUT = "cmd-shift-h";
	const LIMIT = 100;
	const READ_EVERY_MS = 5_000;
	const KEPT = "atlas.sessionScope";
	const SCOPES: { value: Scope; label: string }[] = [
		{ value: "workspace", label: m.project_chat_sessions_here() },
		{ value: "project", label: m.project_chat_sessions_project() },
		{ value: "all", label: m.project_chat_sessions_everywhere() },
	];
	const HEADS: Record<When, () => string> = {
		open: m.project_chat_sessions_open,
		today: m.project_chat_sessions_today,
		yesterday: m.project_chat_sessions_yesterday,
		earlier: m.project_chat_sessions_earlier,
	};

	const kept = localStorage.getItem(KEPT);
	let scope = $state<Scope>(SCOPES.find((s) => s.value === kept)?.value ?? "project");
	let query = $state("");
	let found = $state.raw<Sessions>();
	let error = $state("");
	let at = $state(0);
	let search = $state<HTMLInputElement>();
	let list = $state<HTMLElement>();
	let here = $state<HTMLSpanElement>();

	const rows = $derived((found?.sessions ?? []).filter((s) => usable(s) && s.conversation !== self));
	const groups = $derived(byWhen(rows));

	let asked = 0;
	async function read() {
		const mine = ++asked;
		try {
			const r = await listSessions({ cwds: foldersOf(from.worktreeId, scope), query, limit: LIMIT });
			if (mine !== asked) return;
			// The row under the cursor stays the same one when another moves above it.
			const now = rows[at] && keyOf(rows[at]);
			found = r;
			error = "";
			at = Math.max(
				0,
				rows.findIndex((s) => keyOf(s) === now),
			);
		} catch (e) {
			if (mine === asked) error = errText(e);
		}
	}
	$effect(() => {
		if (!open) return;
		void [scope, query];
		// Typing waits for a pause; the first read does not.
		const first = setTimeout(() => void read(), untrack(() => found) ? 120 : 0);
		return () => clearTimeout(first);
	});
	$effect(() => (open ? clock.every(READ_EVERY_MS, () => void read()) : undefined));

	async function opened(next: boolean) {
		open = next;
		if (!next) return;
		query = "";
		at = 0;
		await tick();
		search?.focus();
	}

	function pick(s: Session, beside: boolean) {
		open = false;
		void goSession(s, beside ? { ...from, instead: undefined } : from);
	}

	const primary = (e: KeyboardEvent | MouseEvent) => e.metaKey || e.ctrlKey;

	async function onkeydown(e: KeyboardEvent) {
		if (e.isComposing || e.keyCode === 229 || !rows.length) return;
		if (e.key === "ArrowDown" || e.key === "ArrowUp") {
			e.preventDefault();
			at = (at + (e.key === "ArrowDown" ? 1 : rows.length - 1)) % rows.length;
			await tick();
			list?.querySelector(`#session-${at}`)?.scrollIntoView({ block: "nearest" });
		} else if (e.key === "Enter" && rows[at]) {
			e.preventDefault();
			pick(rows[at], primary(e));
		}
	}

	function global(e: KeyboardEvent) {
		if (!strokesOf(e).includes(normalize(SHORTCUT)!)) return;
		if (!open && !ownsKey(e, here)) return;
		e.preventDefault();
		void opened(!open);
	}
</script>

<svelte:window onkeydown={global} />
<span bind:this={here} hidden></span>

<Popover
	class="session-picker"
	side="bottom"
	align="end"
	label={m.project_chat_sessions()}
	bind:open
	onOpenChange={(v) => void opened(v)}
>
	{#snippet triggerChild(props)}
		<button
			type="button"
			{...props}
			class="history"
			aria-label={m.project_chat_sessions()}
			title={`${m.project_chat_sessions_hint()} (${kbd(SHORTCUT)})`}
		>
			<History size={15} />
		</button>
	{/snippet}
	<div class="picker">
		<input
			class="atlas-field"
			type="search"
			role="combobox"
			placeholder={m.project_chat_sessions_search()}
			aria-label={m.project_chat_sessions_search()}
			aria-expanded="true"
			aria-controls="chat-sessions"
			aria-activedescendant={rows[at] ? `session-${at}` : undefined}
			bind:this={search}
			bind:value={query}
			oninput={() => (at = 0)}
			{onkeydown}
		/>
		<SegmentedControl
			size="sm"
			fullWidth
			aria-label={m.project_chat_sessions_show()}
			value={scope}
			items={SCOPES}
			onchange={(v) => {
				scope = v as Scope;
				localStorage.setItem(KEPT, scope);
			}}
		/>
		{#if error}<p role="alert">{m.project_chat_sessions_failed({ error })}</p>{/if}
		<div
			class="list"
			id="chat-sessions"
			role="listbox"
			aria-label={m.project_chat_sessions()}
			bind:this={list}
		>
			{#each groups as group (group.when)}
				<div role="group" aria-label={HEADS[group.when]()}>
					<p class="when" aria-hidden="true">{HEADS[group.when]()}</p>
					{#each group.rows as s (keyOf(s))}
						{@const i = rows.indexOf(s)}
						<button
							type="button"
							role="option"
							tabindex="-1"
							id="session-{i}"
							class:at={i === at}
							aria-selected={i === at}
							onpointermove={() => (at = i)}
							onclick={(e) => pick(s, primary(e))}
						>
							<SessionRow {s} folder={scope !== "workspace"} />
						</button>
					{/each}
				</div>
			{:else}
				{#if found && !error}
					<p>{query ? m.project_chat_sessions_no_match({ query }) : m.project_chat_sessions_none()}</p>
				{/if}
			{/each}
		</div>
		{#if found?.more && !query}<p>{m.project_chat_sessions_more()}</p>{/if}
		{#if found?.unreadable?.length}<p>{m.project_chat_sessions_unreadable()}</p>{/if}
		{#if rows.length}<p class="keys">{m.project_chat_sessions_keys({ beside: kbd("cmd-enter") })}</p>{/if}
	</div>
</Popover>

<style>
	/* The kit's own limit is narrower than this list. */
	:global(.ca-floating.session-picker) {
		max-width: calc(100vw - 16px);
	}
	.picker {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(440px, calc(100vw - 48px));
		min-width: 0;
	}
	.list {
		/* One height for a list that is being read, a short one and a long one: nothing under the pointer moves. */
		height: min(420px, 50vh);
		overflow-y: auto;
	}
	.when {
		margin: 0;
		padding: 8px 8px 2px;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.history {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		color: var(--ca-text-secondary);
	}
	.history:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	button {
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		cursor: default;
	}
	[role="option"] {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 6px 8px;
	}
	button.at {
		background: var(--ca-vibrancy-fill);
	}
	p {
		margin: 0;
		padding: 0 8px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.list p {
		padding-top: 12px;
	}
</style>
