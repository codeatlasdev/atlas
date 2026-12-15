<!-- A crew server's shared Rust toolchain: what is installed, what the crew's projects pin that it lacks, and the Install button that runs `atlas crew toolchain sync`. Hidden on a server with no shared home. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Spinner } from "@codeatlasdev/ui";
	import Row from "#lib/settings/Row.svelte";
	import { CrewToolchain, pinKey } from "#lib/crew/toolchain/toolchain.svelte.ts";
	import { missingParts } from "#lib/crew/toolchain/wire.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, ct: given }: { hostKey: string; ct?: CrewToolchain } = $props();

	// Made once per row (see BrowsersRow): never from a prop default.
	// svelte-ignore state_referenced_locally
	const ct = given ?? new CrewToolchain(hostKey, () => crew.servers.find((h) => h.key === hostKey)?.admin);
	const status = $derived(ct.status);
	const unmet = $derived(status ? status.projects.filter((p) => !p.met) : []);

	onMount(() => void ct.load());
</script>

{#if status?.isolated}
	<Row
		id="crew-toolchain-{hostKey}"
		label={m.crew_settings_toolchain_row_label()}
		description={m.crew_settings_toolchain_row_description()}
		stack
	>
		<div class="toolchain" data-testid="crew-toolchain">
			<p class="state">
				{status.toolchains.length > 0
					? m.crew_settings_toolchain_row_installed({ names: status.toolchains.join(", ") })
					: m.crew_settings_toolchain_row_none()}
			</p>
			{#each status.projects as p (p.channel + p.components.join() + p.targets.join())}
				<p class="state" class:ok={p.met} data-testid="crew-toolchain-pin">
					{#if p.met}
						{m.crew_settings_toolchain_row_met({ channel: p.channel })}
					{:else if p.missing.toolchain}
						{m.crew_settings_toolchain_row_lacks_channel({ channel: p.channel })}
					{:else}
						{m.crew_settings_toolchain_row_lacks_parts({ channel: p.channel, parts: missingParts(p) })}
					{/if}
				</p>
			{/each}

			{#if unmet.length > 0}
				<!-- i18n-ignore: an example user@host, not prose -->
				<input
					class="input"
					type="text"
					placeholder="ubuntu@my-server.com"
					aria-label={m.crew_settings_toolchain_row_admin_ssh_address()}
					bind:value={ct.address}
					disabled={ct.installing}
				/>
				<p class="hint">{m.crew_settings_toolchain_row_address_hint()}</p>
				{#if ct.needsPassword}
					<input
						class="input"
						type="password"
						placeholder={m.crew_settings_toolchain_row_sudo_password()}
						aria-label={m.crew_settings_toolchain_row_sudo_password()}
						bind:value={ct.password}
						disabled={ct.installing}
					/>
				{/if}
				<div class="line">
					{#each unmet as p (p.channel + p.components.join() + p.targets.join())}
						<Button
							size="sm"
							variant="outlined"
							disabled={!ct.canInstall()}
							onclick={() => void ct.install(p)}
						>
							{#if ct.installingPin === pinKey(p)}<Spinner size={12} />
								{m.crew_settings_toolchain_row_installing()}{:else}{m.crew_settings_toolchain_row_install({
									channel: p.channel,
								})}{/if}
						</Button>
					{/each}
				</div>
			{/if}
			{#if ct.installError}
				<p class="error" role="alert">{ct.installError}</p>
			{/if}
			{#if ct.log.length > 0}
				<pre class="log" aria-label={m.crew_settings_toolchain_row_install_log()}>{ct.log.join("\n")}</pre>
			{/if}
		</div>
	</Row>
{/if}

<style>
	.toolchain {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: 100%;
	}
	.line {
		display: flex;
		gap: 8px;
		align-items: center;
		flex-wrap: wrap;
	}
	.input {
		min-width: 160px;
		height: 28px;
		padding: 0 8px;
		border-radius: 6px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base, transparent);
		color: var(--ca-text-primary);
		font-size: 12px;
		outline: none;
	}
	.input:focus {
		border-color: var(--ca-brand-main);
	}
	.hint,
	.state {
		font-size: 12px;
		color: var(--ca-text-secondary);
		margin: 0;
		line-height: 1.5;
	}
	.state.ok {
		color: var(--ca-semantic-success);
	}
	.error {
		font-size: 12px;
		margin: 0;
		color: var(--ca-semantic-error, #ef4444);
	}
	.log {
		margin: 0;
		max-height: 180px;
		overflow: auto;
		padding: 8px 10px;
		border-radius: 6px;
		background: var(--ca-surface-sunken);
		color: var(--ca-text-secondary);
		font-size: 11.5px;
		line-height: 1.45;
		white-space: pre-wrap;
		word-break: break-word;
	}
</style>
