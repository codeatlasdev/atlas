<!--
  "Invite someone" (#1313): the owner picks a role and a time, and gets a link, a QR code, a short code and a message to
  paste. Owner only: hostd refuses anyone else with a coded reason, shown here with what to do. The token exists in this
  dialog only (hostd keeps a hash), so closing it forgets the link; the list of pending invites renews one on demand.
-->
<script lang="ts">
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
	import { dateTime, relativeTime } from "#lib/i18n/fmt.ts";
	import { InviteForm } from "#lib/crew/invite/inviteForm.svelte.ts";
	import {
		abilityPhrases,
		canSentence,
		cannotSentence,
		EXPIRY_SECONDS,
		expiryLabel,
		ROLES,
		roleWord,
		type Created,
	} from "#lib/crew/invite/invite.ts";
	import { m } from "#lib/i18n/m.ts";

	let {
		open = $bindable(false),
		server,
		onCreated,
	}: {
		open: boolean;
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

	// A closed dialog forgets everything, the link included; an open one reads what the roles allow.
	$effect(() => {
		if (open) void form.loadRoles();
		else form.again();
	});

	const expiryOptions = $derived(EXPIRY_SECONDS.map((s) => ({ value: String(s), label: expiryLabel(s) })));
	const row = $derived(form.roles.find((r) => r.role === form.role));
	const can = $derived(form.created ? abilityPhrases(form.created.can) : []);
	const cannot = $derived(form.created ? abilityPhrases(form.created.cannot) : []);
</script>

<Dialog
	bind:open
	title={m.crew_invite_title()}
	description={form.phase === "done"
		? m.crew_invite_done_description({ server: entry?.name ?? "" })
		: m.crew_invite_description({ server: entry?.name ?? "" })}
	size="md"
>
	{#if form.phase === "done" && form.created}
		{@const c = form.created}
		<div class="done" data-testid="invite-done">
			<div class="top">
				<div class="qr" role="img" aria-label={m.crew_invite_qr_label()}>{@html renderSVG(c.link)}</div>
				<div class="facts">
					<p class="who">
						{m.crew_invite_for({ role: roleWord(c.invite.role) })}{#if c.invite.name}:
							<strong>{c.invite.name}</strong>{/if}
					</p>
					<p class="when">
						{m.crew_invite_expires({
							when: dateTime(c.invite.expires_at * 1000),
							relative: relativeTime(c.invite.expires_at * 1000),
						})}
					</p>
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
					<div class="code-line">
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

			<div class="can">
				<div>
					<h3>{m.crew_invite_can_title()}</h3>
					<ul>
						{#each can as p (p)}<li>{p}</li>{/each}
					</ul>
				</div>
				<div>
					<h3>{m.crew_invite_cannot_title()}</h3>
					<ul>
						{#each cannot as p (p)}<li>{p}</li>{/each}
					</ul>
				</div>
			</div>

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
			<SegmentedControl
				aria-label={m.crew_invite_role_label()}
				value={form.role}
				fullWidth
				items={ROLES.map((r) => ({ value: r, label: roleWord(r) }))}
				onchange={(v) => (form.role = v as typeof form.role)}
			/>
			<p class="role-hint" aria-live="polite">
				{#if row}{canSentence(row.can)} {cannotSentence(row.cannot)}{:else}{m.crew_invite_role_loading()}{/if}
			</p>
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
		color: var(--ca-text-muted);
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
		gap: 6px;
	}
	.code {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 16px;
		letter-spacing: 0.04em;
		color: var(--ca-text-primary);
	}
	.id-label {
		font-size: 12px;
		color: var(--ca-text-muted);
	}
	.id {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		font-size: 11px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.can {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 16px;
	}
	.can h3 {
		margin: 0 0 4px;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.can ul {
		margin: 0;
		padding-left: 16px;
		font-size: 12px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.copy {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
	}
</style>
