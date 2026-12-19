<!--
  The join sheet (#1313): what a person sees when they open an invite link. It states, before anything is paired, which
  server and who invites, the role, what that role can and cannot do (written from the table hostd enforces), and the
  crewmates on it. Join asks only for a display name and, optionally, a GitHub login. Every way an invite fails has its
  own words and a next step; the first screen after joining is the crew with a hello from each crewmate.
-->
<script lang="ts">
	import { CircleAlert, CircleCheck, Clock, RefreshCw } from "@lucide/svelte";
	import { Alert, Button, Dialog, Skeleton, TextField } from "@codeatlasdev/ui";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { joinSheet as s } from "#lib/crew/invite/joinSheet.svelte.ts";
	import { abilityPhrases, firstSentence, roleWord } from "#lib/crew/invite/invite.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const p = $derived(s.preview);
	const server = $derived(p?.server.name ?? s.failure?.args?.server?.toString() ?? "");
	/** Who to ask: the owner by name when they gave one, else the person who made the invite, else "the owner". */
	const owner = $derived(
		(p?.owner.named ? p.owner.name : null) ?? (s.failure?.args?.owner as string | undefined) ?? null,
	);
	const can = $derived(p ? abilityPhrases(p.can) : []);
	const cannot = $derived(p ? abilityPhrases(p.cannot) : []);

	const title = $derived.by(() => {
		switch (s.step) {
			case "done":
				return m.crew_invite_join_done_title({ server });
			case "already":
				return m.crew_invite_join_already_title({ server: s.here?.name ?? "" });
			case "ended":
				return endedTitle();
			case "unreachable":
				return m.crew_invite_join_unreachable_title({ server: server || m.crew_invite_join_this_server() });
			case "newer":
				return m.crew_invite_join_newer_title();
			case "invalid":
				return m.crew_invite_join_invalid_title();
			case "failed":
				return m.crew_invite_join_failed_title();
			default:
				return server ? m.crew_invite_join_title({ server }) : m.crew_invite_join_title_unknown();
		}
	});

	function endedTitle(): string {
		switch (s.ended) {
			case "expired":
				return m.crew_invite_join_expired_title();
			case "used":
				return m.crew_invite_join_used_title();
			case "revoked":
				return m.crew_invite_join_revoked_title();
			default:
				return m.crew_invite_join_locked_title();
		}
	}

	function endedBody(): string {
		const o = owner;
		switch (s.ended) {
			case "expired":
				return o ? m.hostd_wire_invite_expired_owner({ owner: o }) : m.hostd_wire_invite_expired();
			case "used":
				return o ? m.hostd_wire_invite_used_owner({ owner: o }) : m.hostd_wire_invite_used();
			case "revoked":
				return o ? m.hostd_wire_invite_revoked_owner({ owner: o }) : m.hostd_wire_invite_revoked();
			default:
				return o ? m.hostd_wire_invite_locked_owner({ owner: o }) : m.hostd_wire_invite_locked();
		}
	}

	function update() {
		void updates.check();
		updates.section = "general";
		updates.reveal = "updates";
		updates.open = true;
	}

	const invitedBy = $derived(p?.owner.named && p.owner.name ? p.owner.name : (p?.invited_by?.name ?? null));
</script>

<Dialog
	open={s.open}
	onOpenChange={(o) => !o && s.close()}
	{title}
	description={s.step === "ready" && p
		? invitedBy
			? m.crew_invite_join_invited_by({ who: invitedBy, role: roleWord(p.role) })
			: m.crew_invite_join_invited({ role: roleWord(p.role) })
		: undefined}
	size="md"
>
	<div class="sheet" data-testid="join-sheet" data-step={s.step}>
		{#if s.step === "loading"}
			<div class="loading" role="status" aria-label={m.crew_invite_join_loading()}>
				<Skeleton variant="rounded" height={18} width="60%" />
				<Skeleton variant="rounded" height={64} />
				<Skeleton variant="rounded" height={64} />
			</div>
		{:else if (s.step === "ready" || s.step === "joining") && p}
			<div class="faces" aria-label={m.crew_invite_join_crew_label()}>
				{#each p.crewmates as c (c.id)}
					<span class="face" title={c.name}>
						<CrewmateFace seed={c.id} look={c.look} state="idle" size={34} />
						<span class="fname">{c.name}</span>
					</span>
				{:else}
					<p class="muted">{m.crew_invite_join_no_crewmates()}</p>
				{/each}
			</div>

			<div class="can">
				<div>
					<h3>{m.crew_invite_can_title()}</h3>
					<ul>
						{#each can as t (t)}<li>{t}</li>{/each}
					</ul>
				</div>
				<div>
					<h3>{m.crew_invite_cannot_title()}</h3>
					<ul>
						{#each cannot as t (t)}<li>{t}</li>{/each}
					</ul>
				</div>
			</div>

			{#if p.note}
				<blockquote class="note">{p.note}</blockquote>
			{/if}

			<form
				class="fields"
				onsubmit={(e) => {
					e.preventDefault();
					void s.join();
				}}
			>
				<TextField
					label={m.crew_invite_join_name_label()}
					description={m.crew_invite_join_name_hint()}
					bind:value={s.name}
					autocomplete="off"
					disabled={s.step === "joining"}
				/>
				<TextField
					label={m.crew_invite_join_github_label()}
					optional
					description={s.githubError || m.crew_invite_join_github_hint()}
					error={s.githubError !== ""}
					bind:value={s.github}
					autocomplete="off"
					spellcheck={false}
					disabled={s.step === "joining"}
					oninput={() => (s.githubError = "")}
				/>
			</form>
		{:else if s.step === "done" && s.joined?.welcome}
			{@const w = s.joined.welcome}
			<div class="welcome" data-testid="join-welcome">
				<p class="lead">
					<CircleCheck size={16} aria-hidden="true" />
					{m.crew_invite_join_welcome_role({ role: roleWord(w.member.role) })}
				</p>
				{#if w.note}<blockquote class="note">{w.note}</blockquote>{/if}
				<ul class="hellos">
					{#each s.preview?.crewmates ?? [] as c (c.id)}
						<li>
							<CrewmateFace seed={c.id} look={c.look} state="idle" size={36} />
							<div>
								<strong>{c.name}</strong>
								<span>{m.crew_invite_join_hello({ name: c.name, what: firstSentence(c.role) })}</span>
							</div>
						</li>
					{:else}
						<li class="muted">{m.crew_invite_join_no_crewmates()}</li>
					{/each}
				</ul>
			</div>
		{:else if s.step === "already"}
			<p class="body">{m.crew_invite_join_already_body({ server: s.here?.name ?? "" })}</p>
		{:else if s.step === "ended"}
			<div class="problem" role="alert">
				<Clock size={18} aria-hidden="true" />
				<p class="body">{endedBody()}</p>
			</div>
		{:else if s.step === "unreachable"}
			<div class="problem" role="alert">
				<CircleAlert size={18} aria-hidden="true" />
				<div>
					<p class="body">{m.crew_invite_join_unreachable_body()}</p>
					{#if s.failure?.detail}
						<details class="detail">
							<summary>{m.common_details()}</summary>
							<code>{s.failure.detail}</code>
						</details>
					{/if}
				</div>
			</div>
		{:else if s.step === "newer"}
			<div class="problem" role="alert">
				<RefreshCw size={18} aria-hidden="true" />
				<p class="body">{m.crew_invite_join_newer_body()}</p>
			</div>
		{:else if s.step === "invalid"}
			<div class="problem" role="alert">
				<CircleAlert size={18} aria-hidden="true" />
				<div>
					<p class="body">{m.crew_invite_join_invalid_body()}</p>
					{#if s.failure?.detail}
						<details class="detail">
							<summary>{m.common_details()}</summary>
							<code>{s.failure.detail}</code>
						</details>
					{/if}
				</div>
			</div>
		{:else if s.step === "failed"}
			<Alert severity="error" title={m.crew_invite_join_failed_title()}>
				{m.crew_invite_join_failed_body()}
				{#if s.failure?.detail}<code class="inline">{s.failure.detail}</code>{/if}
			</Alert>
		{/if}
	</div>

	{#snippet actions()}
		{#if s.step === "ready" || s.step === "joining"}
			{#if s.reason}<span class="reason" role="note">{s.reason}</span>{/if}
			<Button variant="ghost" onclick={s.close} disabled={s.step === "joining"}>
				{m.common_action_cancel()}
			</Button>
			<Button onclick={s.join} disabled={!s.canJoin} loading={s.step === "joining"}>
				{m.crew_invite_join_action()}
			</Button>
		{:else if s.step === "done"}
			<Button onclick={s.openServer}>{m.crew_invite_join_open_crew()}</Button>
		{:else if s.step === "already"}
			<Button variant="ghost" onclick={s.close}>{m.common_action_close()}</Button>
			<Button onclick={s.openServer}>{m.crew_invite_join_open_server()}</Button>
		{:else if s.step === "unreachable"}
			<Button variant="ghost" onclick={s.close}>{m.common_action_close()}</Button>
			<Button onclick={s.load}>{m.crew_onboarding_connect_step_action_retry()}</Button>
		{:else if s.step === "newer"}
			<Button variant="ghost" onclick={s.close}>{m.common_action_close()}</Button>
			<Button onclick={update}>{m.crew_invite_join_update()}</Button>
		{:else if s.step === "loading"}
			<Button variant="ghost" onclick={s.close}>{m.common_action_cancel()}</Button>
		{:else}
			<Button onclick={s.close}>{m.common_action_close()}</Button>
		{/if}
	{/snippet}
</Dialog>

<style>
	.sheet {
		display: flex;
		flex-direction: column;
		gap: 16px;
		min-height: 120px;
	}
	.loading {
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.faces {
		display: flex;
		flex-wrap: wrap;
		gap: 12px;
	}
	.face {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.muted {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-muted);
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
	.note {
		margin: 0;
		padding: 8px 12px;
		border-left: 2px solid var(--ca-outline-subtle);
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		white-space: pre-wrap;
	}
	.fields {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.reason {
		margin-right: auto;
		font-size: 12px;
		color: var(--ca-text-muted);
	}
	.problem {
		display: flex;
		gap: 10px;
		align-items: flex-start;
		color: var(--ca-text-secondary);
	}
	.body {
		margin: 0;
		font-size: 13px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.detail summary {
		cursor: pointer;
		font-size: 12px;
		color: var(--ca-text-muted);
	}
	.detail code,
	.inline {
		display: block;
		margin-top: 4px;
		font-size: 12px;
		overflow-wrap: anywhere;
	}
	.welcome {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.lead {
		display: flex;
		align-items: center;
		gap: 6px;
		margin: 0;
		font-size: 14px;
		color: var(--ca-text-primary);
	}
	.hellos {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 10px;
	}
	.hellos li {
		display: flex;
		gap: 10px;
		align-items: center;
		font-size: 13px;
		color: var(--ca-text-secondary);
	}
	.hellos strong {
		display: block;
		color: var(--ca-text-primary);
	}
</style>
