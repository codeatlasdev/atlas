<!--
  "Invite someone" (#1313): the owner picks a role and a time, and gets a short code to read aloud, with the link, its QR
  code and a message to paste one step behind (a server without short codes shows those and the long code first). Owner only: hostd refuses anyone else with a coded reason, shown here with what to do. The token exists in this
  dialog only (hostd keeps a hash), so closing it forgets the link; the list of pending invites renews one on demand.
  What the person sees is chosen here too: one project (a crew group) and nothing else, or the whole server.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { discardGuard } from "#lib/discardGuard.ts";
	import {
		Alert,
		Button,
		CopyButton,
		Dialog,
		Select,
		SegmentedControl,
		TextArea,
		TextField,
	} from "@codeatlasdev/ui";
	import { renderSVG } from "uqr";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { dateTime, timeUntil } from "#lib/i18n/fmt.ts";
	import { InviteForm } from "#lib/crew/invite/inviteForm.svelte.ts";
	import {
		EXPIRY_SECONDS,
		expiryLabel,
		inviteTo,
		ROLES,
		roleSentences,
		roleWord,
		type Created,
	} from "#lib/crew/invite/invite.ts";
	import { roleLabel } from "#lib/crew/people/roleText.ts";
	import ShortCode from "#lib/components/pairing/ShortCode.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		open = $bindable(false),
		server,
		project = "",
		onCreated,
	}: {
		open: boolean;
		/** The crew group the dialog opens on (`""`: the whole server): what the person was looking at when they asked. */
		project?: string;
		/** The routing key of the crew server (`ssh:user@host`, `iroh:<node>`): what `hostCall` takes as `host`. */
		server: string;
		onCreated?: (c: Created) => void;
	} = $props();

	const entry = $derived(crew.servers.find((h) => h.key === server));
	const form = new InviteForm(
		() => server,
		() => entry?.name ?? "",
		(c) => onCreated?.(c),
	);

	const dismiss = discardGuard(
		() => form.phase !== "done" && !!(form.name.trim() || form.note.trim()),
		(v) => (open = v),
	);

	// A closed dialog forgets everything, the link included; an open one reads what the roles and the server allow.
	$effect(() => {
		if (!open) return form.again();
		const at = project;
		untrack(() => {
			form.project = at;
			void form.loadRoles();
			void form.loadCaps();
		});
	});

	const groups = $derived(entry?.groups ?? []);
	const seen = $derived([
		...groups.map((g) => ({ value: g.id, label: m.crew_invite_sees_project({ project: g.name }) })),
		{ value: "", label: m.crew_invite_sees_all() },
	]);
	const chosen = $derived(groups.find((g) => g.id === form.project));
	const asked = $derived(groups.find((g) => g.id === project));
	/** Kept to a project by what hostd answers, but able to have a crewmate read the disk of the others. */
	const sharedUser = $derived(
		!!chosen && form.role === "operator" && !!entry?.crewmates.some((c) => c.hook_task_unbound),
	);

	const expiryOptions = $derived(EXPIRY_SECONDS.map((s) => ({ value: String(s), label: expiryLabel(s) })));
	const row = $derived(form.roles.find((r) => r.role === form.role));
	const said = $derived(
		form.created
			? roleSentences(
					form.created.invite.role,
					form.created.can,
					form.created.cannot,
					form.created.invite.projects,
				)
			: null,
	);
	const rowSaid = $derived(
		row
			? roleSentences(
					row.role,
					row.can,
					row.cannot,
					chosen && [{ group: chosen.id, name: chosen.name, role: form.role }],
				)
			: null,
	);
	const to = $derived(inviteTo(entry?.name ?? "", form.created?.invite.projects));
</script>

{#snippet qr(c: Created)}
	<div class="qr" role="img" aria-label={m.crew_invite_qr_label()}>{@html renderSVG(c.link)}</div>
{/snippet}

{#snippet facts(c: Created)}
	<p class="who">
		{m.crew_invite_for({ role: roleWord(c.invite.role) })}{#if c.invite.name}:
			<strong>{c.invite.name}</strong>{/if}
	</p>
	<p class="when">
		{m.crew_invite_expires({
			when: dateTime(c.invite.expires_at * 1000),
			relative: timeUntil(c.invite.expires_at * 1000),
		})}
	</p>
{/snippet}

{#snippet can()}
	{#if said}
		<div class="can">
			<p>{said.can}</p>
			<p>{said.cannot}</p>
		</div>
	{/if}
{/snippet}

{#snippet copies(c: Created)}
	<div class="copy">
		<CopyButton
			variant="filled"
			label={m.crew_invite_copy_message()}
			value={form.message}
			toast={m.crew_invite_message_copied()}
		/>
		<CopyButton
			variant="outlined"
			label={m.crew_invite_copy_link()}
			value={c.link}
			toast={m.crew_invite_link_copied()}
		/>
	</div>
{/snippet}

<Dialog
	bind:open={() => open, dismiss.set}
	title={m.crew_invite_title()}
	description={form.phase === "done"
		? m.crew_invite_done_description({ server: to })
		: m.crew_invite_description({ server: entry?.name ?? "" })}
	size="md"
>
	{#if form.phase === "done" && form.created}
		{@const c = form.created}
		<div class="done" data-testid="invite-done">
			{#if c.short_code}
				<div class="facts">
					{@render facts(c)}
				</div>
				<ShortCode
					code={c.short_code}
					expiresAt={form.madeAt + (c.short_expires_in_s ?? 0) * 1000}
					hint={m.pairing_hint_invite()}
					onrenew={form.renew}
					renewNote={m.pairing_renew_note()}
					busy={form.renewing}
				/>
				{#if form.error}
					<Alert severity="error" title={m.crew_invite_failed_title()}>{form.error}</Alert>
				{/if}
				{@render can()}
				<details class="behind">
					<summary>{m.pairing_send_link()}</summary>
					<div class="inner">
						{@render qr(c)}
						{@render copies(c)}
					</div>
				</details>
			{:else}
				<div class="top">
					{@render qr(c)}
					<div class="facts">
						{@render facts(c)}
						<div class="code-line">
							<span class="code ca-selectable" aria-label={m.crew_invite_code_label()}>{c.code}</span>
							<CopyButton
								size="sm"
								variant="ghost"
								label={m.crew_invite_copy_code()}
								value={c.code}
								toast={m.crew_invite_code_copied()}
							/>
						</div>
						<div class="code-line id-line">
							<span class="id-label">{m.crew_invite_server_id_label()}</span>
							<span class="id ca-selectable">{c.node}</span>
							<CopyButton
								size="sm"
								variant="ghost"
								label={m.crew_invite_copy_server_id()}
								value={c.node}
								toast={m.crew_invite_server_id_copied()}
							/>
						</div>
						<p class="hint">{m.crew_invite_code_hint()}</p>
					</div>
				</div>
				{@render can()}
				{@render copies(c)}
			{/if}
			<p class="hint">{m.crew_invite_single_use()}</p>
		</div>
	{:else}
		<form
			class="form"
			onsubmit={(e) => {
				e.preventDefault();
				void form.create();
			}}
		>
			{#if groups.length && form.perProject !== false}
				<Select
					label={m.crew_invite_sees_label()}
					value={form.project}
					options={seen}
					onchange={(v) => (form.project = v)}
					disabled={form.busy}
				/>
			{:else if asked}
				<Alert severity="info" title={m.crew_invite_sees_old_title({ project: asked.name })}>
					{m.crew_invite_sees_old({ server: entry?.name ?? "" })}
				</Alert>
			{/if}
			<SegmentedControl
				aria-label={m.crew_invite_role_label()}
				value={form.role}
				fullWidth
				items={ROLES.map((r) => ({ value: r, label: roleLabel(r) }))}
				onchange={(v) => (form.role = v as typeof form.role)}
			/>
			<p class="role-hint" aria-live="polite">
				{#if rowSaid}{rowSaid.can} {rowSaid.cannot}{:else}{m.crew_invite_role_loading()}{/if}
			</p>
			{#if sharedUser}
				<Alert severity="warning" title={m.crew_invite_shared_user_title()}>
					{m.crew_invite_shared_user({ server: entry?.name ?? "" })}
				</Alert>
			{/if}
			<TextField
				label={m.crew_invite_name_label()}
				optional
				description={m.crew_invite_name_hint()}
				bind:value={form.name}
				autocomplete="off"
				disabled={form.busy}
			/>
			<Select
				label={m.crew_invite_expiry_label()}
				value={String(form.expiry)}
				options={expiryOptions}
				onchange={(v) => (form.expiry = Number(v))}
				disabled={form.busy}
			/>
			<TextArea
				label={m.crew_invite_note_label()}
				optional
				description={m.crew_invite_note_hint()}
				rows={2}
				maxlength={280}
				bind:value={form.note}
				disabled={form.busy}
			/>
			{#if form.phase === "failed"}
				<Alert severity="error" title={m.crew_invite_failed_title()}>
					<span data-testid="invite-error">{form.error}</span>
				</Alert>
			{/if}
		</form>
	{/if}

	{#snippet actions()}
		{#if form.phase === "done"}
			<Button variant="ghost" onclick={form.again}>{m.crew_invite_another()}</Button>
			<Button onclick={() => (open = false)}>{m.common_action_done()}</Button>
		{:else}
			<Button variant="ghost" onclick={() => (open = false)}>{m.common_action_cancel()}</Button>
			<Button onclick={form.create} loading={form.busy}>
				{form.phase === "failed" ? m.crew_invite_retry() : m.crew_invite_create()}
			</Button>
		{/if}
	{/snippet}
</Dialog>

<style>
	.form,
	.done {
		display: flex;
		flex-direction: column;
		gap: 14px;
	}
	.role-hint,
	.hint,
	.when {
		margin: 0;
		font-size: 12px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	/* The room of the longest answer, so the fields under it stay put when it arrives or the role changes. */
	.role-hint {
		min-height: 5lh;
	}
	.who {
		margin: 0;
		font-size: 14px;
		color: var(--ca-text-primary);
	}
	.top {
		display: flex;
		gap: 18px;
		align-items: flex-start;
	}
	.qr {
		flex: none;
		width: 148px;
		height: 148px;
		box-sizing: border-box;
		padding: 8px;
		border-radius: 10px;
		background: #fff;
	}
	.qr :global(svg) {
		width: 100%;
		height: 100%;
	}
	.facts {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	.code-line {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 0 6px;
	}
	.code {
		white-space: nowrap;
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 15px;
		letter-spacing: 0.02em;
		color: var(--ca-text-primary);
	}
	.id-label {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	/* The server id is 64 characters: the label and the button share a row, the id takes the one below. */
	.id-line .id {
		order: 3;
		flex: 1 1 100%;
	}
	.id {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 11px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.can {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.can p {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.behind summary {
		cursor: pointer;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.behind .inner {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 16px;
		margin-top: 12px;
	}
	.copy {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
	}
</style>
