<!-- The AG-UI endpoint of one crew server (#707): turn it on, move it, and mint or revoke the tokens that open it.
     A server that has none of the commands (no `agui` cap) shows nothing. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { StatusChip, Button, Checkbox, NumberField, Switch, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import Row from "#lib/settings/Row.svelte";
	import {
		createToken,
		isLoopback,
		liveTokens,
		loadEndpoint,
		revokeToken,
		setListener,
		type AguiEndpoint,
		type AguiScope,
	} from "#lib/crew/agui.ts";
	import { dateTime } from "#lib/i18n/fmt.ts";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";

	let { hostKey }: { hostKey: string } = $props();

	let endpoint = $state<AguiEndpoint | null>(null);
	let busy = $state(false);
	let bind = $state("");
	let port = $state<number | null>(null);
	let allowRemote = $state(false);
	let name = $state("");
	let act = $state(false);
	let trusted = $state(false);
	let endUsers = $state(false);
	/** The secret of the token just made: shown here once, dropped when the page goes. */
	let fresh = $state("");

	function take(e: AguiEndpoint) {
		endpoint = e;
		bind = e.listener.bind;
		port = e.listener.port;
		allowRemote = e.listener.allowRemote;
	}

	onMount(() => {
		loadEndpoint(hostKey)
			.then(take)
			.catch(() => {});
	});

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const toggle = (enabled: boolean) => run(async () => take(await setListener(hostKey, { enabled })));
	const apply = () =>
		run(async () =>
			take(
				await setListener(hostKey, {
					bind: bind.trim(),
					port: port ?? 0,
					allow_remote: allowRemote,
				}),
			),
		);
	const create = () =>
		run(async () => {
			const scopes: AguiScope[] = act ? ["read", "act"] : ["read"];
			const r = await createToken(hostKey, {
				name: name.trim(),
				scopes,
				crewmates: ["*"],
				trusted: trusted && !endUsers,
				endUsers,
			});
			fresh = r.secret;
			name = "";
			trusted = false;
			endUsers = false;
			take(await loadEndpoint(hostKey));
		});
	const revoke = (id: string, tokenName: string) =>
		run(async () => {
			const ok = await confirmDialog(m.crew_agui_token_revoke_confirm({ name: tokenName }), {
				confirmLabel: m.crew_agui_token_revoke(),
				destructive: true,
			});
			if (!ok) return;
			await revokeToken(hostKey, id);
			take(await loadEndpoint(hostKey));
		});
</script>

{#if endpoint}
	<Row id="crew-agui" label={m.crew_agui_endpoint_title()} description={m.crew_agui_endpoint_description()}>
		<Switch
			aria-label={m.crew_agui_endpoint_serve()}
			checked={endpoint.listener.enabled}
			disabled={busy}
			onchange={(v) => void toggle(v)}
		/>
	</Row>
	<Row
		id="crew-agui-listener"
		label={m.crew_agui_endpoint_address()}
		description={m.crew_agui_endpoint_serve_hint()}
		stack
	>
		{#snippet state()}
			{@const listener = endpoint!.listener}
			<StatusChip
				status={listener.running ? "success" : listener.error ? "error" : "neutral"}
				label={listener.running
					? m.crew_agui_endpoint_listening({ addr: listener.addr ?? "" })
					: (listener.error ?? m.crew_agui_endpoint_stopped())}
			/>
		{/snippet}
		{#snippet below()}
			<div class="form">
				<TextField bind:value={bind} aria-label={m.crew_agui_endpoint_address()} autocomplete="off" />
				<NumberField
					bind:value={port}
					min={1}
					max={65535}
					steppers={false}
					label={m.crew_agui_endpoint_port()}
					hideLabel
				/>
				<Button variant="outlined" size="sm" onclick={apply} disabled={busy || !bind.trim() || !port}>
					{m.crew_agui_endpoint_apply()}
				</Button>
			</div>
			<Checkbox bind:checked={allowRemote} label={m.crew_agui_endpoint_remote()} />
			{#if !isLoopback(bind) || allowRemote}
				<p class="warn" role="note">{m.crew_agui_endpoint_cleartext()}</p>
			{/if}
		{/snippet}
	</Row>
	<Row id="crew-agui-tokens" label={m.crew_agui_tokens_title()} description={m.crew_agui_tokens_hint()} stack>
		{@const tokens = liveTokens(endpoint.tokens)}
		{#if tokens.length === 0}
			<span class="state muted">{m.crew_agui_tokens_none()}</span>
		{:else}
			<ul class="tokens">
				{#each tokens as t (t.id)}
					<li>
						<span class="t-name">{t.name}</span>
						<code>{t.prefix}…</code>
						<span class="state muted">
							{t.scopes.includes("act") ? m.crew_agui_token_scope_act() : m.crew_agui_token_scope_read()}
							{#if t.endUsers}
								· {m.crew_agui_token_end_users_badge()}
								· {m.crew_agui_token_end_user_limits({
									streams: t.endUserStreams ?? 0,
									runs: t.endUserRuns ?? 0,
								})}
							{:else if t.trusted}
								· {m.crew_agui_token_trusted()}
							{/if}
							· {t.lastUsed ? dateTime(t.lastUsed * 1000) : m.crew_agui_token_never_used()}
						</span>
						<Button size="sm" variant="ghost" disabled={busy} onclick={() => void revoke(t.id, t.name)}>
							{m.crew_agui_token_revoke()}
						</Button>
					</li>
				{/each}
			</ul>
		{/if}
		{#snippet below()}
			{#if fresh}
				<p class="secret" role="status">
					{m.crew_agui_token_secret()} <code>{fresh}</code>
				</p>
			{/if}
			<div class="form">
				<TextField
					bind:value={name}
					placeholder={m.crew_agui_token_name()}
					aria-label={m.crew_agui_token_name()}
				/>
				<Checkbox bind:checked={act} label={m.crew_agui_token_scope_act()} />
				<Checkbox
					bind:checked={trusted}
					disabled={!act || endUsers}
					title={m.crew_agui_token_trusted_hint()}
					label={m.crew_agui_token_trusted()}
				/>
				<Checkbox
					bind:checked={endUsers}
					disabled={!act}
					title={m.crew_agui_token_end_users_hint()}
					label={m.crew_agui_token_end_users()}
				/>
				<Button variant="outlined" size="sm" onclick={create} disabled={busy || !name.trim()}>
					{m.crew_agui_token_create()}
				</Button>
			</div>
		{/snippet}
	</Row>
{/if}

<style>
	.form {
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
	}
	.form > :global(:first-child) {
		flex: 1 1 160px;
	}
	.state {
		font-size: 12px;
	}
	.muted {
		color: var(--ca-text-secondary);
	}
	.tokens {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.tokens li {
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
	}
	.t-name {
		font-weight: 600;
		font-size: 12.5px;
	}
	.warn {
		margin: 6px 0 0;
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
	.secret {
		margin: 0 0 6px;
		font-size: 12px;
		word-break: break-all;
	}
</style>
