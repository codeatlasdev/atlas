<!--
  What this server is connected to, one tile each. A press goes to its row in Integrations. Every tile is there from
  the start, so nothing moves when an answer arrives.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { loadEndpoint } from "#lib/crew/agui.ts";
	import { CapabilitiesState } from "#lib/crew/capabilities.svelte.ts";
	import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
	import { loadTelegramStatus } from "#lib/crew/settings/telegram.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, online }: { hostKey: string; online: boolean } = $props();

	// svelte-ignore state_referenced_locally
	const caps = new CapabilitiesState(hostKey, null);
	/** `null`: not read yet; `"unread"`: the server could not say. */
	let telegram = $state<boolean | "unread" | null>(null);
	let apps = $state<boolean | "unread" | null>(null);
	/** Why the server could not say, per tile. */
	let why = $state<Record<string, string>>({});

	$effect(() => {
		void crew.capabilitiesRev;
		if (online) untrack(() => void caps.load());
	});
	$effect(() => {
		if (!online) return;
		untrack(() => {
			void githubCrew.loadServers([hostKey]);
			loadTelegramStatus(hostKey).then(
				(s) => (telegram = s.configured),
				(e) => ((telegram ??= "unread"), (why["crew-telegram"] = errText(e))),
			);
			loadEndpoint(hostKey).then(
				(e) => (apps = e.listener.enabled),
				(e) => ((apps ??= "unread"), (why["crew-agui"] = errText(e))),
			);
		});
	});

	const word = (v: boolean | "unread" | null) =>
		v === null && online
			? m.crew_settings_browsers_row_checking()
			: v === null || v === "unread"
				? m.crew_server_page_home_unread()
				: v
					? m.computers_state_live()
					: m.crew_workspace_github_accounts_not_connected();

	const tiles = $derived.by(() => {
		const gh = githubCrew.statuses.get(hostKey);
		const github = gh ? !!(gh.login || gh.app) : githubCrew.errors.has(hostKey) ? "unread" : null;
		const count = caps.list?.servers.length;
		const mcp =
			count === undefined
				? word(caps.error ? "unread" : null)
				: count === 0
					? word(false)
					: count === 1
						? m.crew_server_page_home_registered_one()
						: m.crew_server_page_home_registered({ count });
		const reason: Record<string, string | undefined> = {
			...why,
			"crew-github-app": githubCrew.errors.get(hostKey),
			"crew-capability-servers": caps.error ?? undefined,
		};
		const list = [
			// i18n-ignore: a product name
			{ item: "crew-github-app", name: "GitHub", on: github === true, said: word(github) },
			{
				item: "crew-telegram",
				name: m.crew_settings_telegram_row_telegram(),
				on: telegram === true,
				said: word(telegram),
			},
			{ item: "crew-capability-servers", name: m.chat_menu_servers(), on: !!count, said: mcp },
			{ item: "crew-agui", name: m.crew_server_page_home_apps(), on: apps === true, said: word(apps) },
		];
		const unread = m.crew_server_page_home_unread();
		return list.map((t) => ({ ...t, why: t.said === unread ? reason[t.item] : undefined }));
	});
</script>

<section aria-labelledby="home-links">
	<h3 id="home-links">{m.crew_workspace_integrations_catalog_integrations()}</h3>
	<ul>
		{#each tiles as t (t.item)}
			<li>
				<button
					data-link={t.item}
					onclick={() => crewNav.openSettings({ hostKey, section: "integrations", item: t.item })}
				>
					<span class="name">{t.name}</span>
					<span class="said" class:on={t.on}><i aria-hidden="true"></i>{t.said}</span>
					{#if t.why}<small>{t.why}</small>{/if}
				</button>
			</li>
		{/each}
	</ul>
</section>

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h3 {
		margin: 0;
		padding: 0 2px;
		font-size: 13px;
		font-weight: 650;
		color: var(--ca-text-primary);
	}
	ul {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(min(150px, 100%), 1fr));
		gap: 8px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		min-width: 0;
	}
	button {
		display: flex;
		flex: 1;
		min-width: 0;
		flex-direction: column;
		gap: 4px;
		padding: 10px 12px;
		border-radius: 12px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-raised);
		color: inherit;
		font: inherit;
		text-align: left;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	button:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.name {
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.said {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	small {
		font-size: 11px;
		line-height: 1.35;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	i {
		flex: none;
		width: 7px;
		height: 7px;
		border-radius: 50%;
		border: 1.5px solid var(--ca-text-secondary);
		box-sizing: border-box;
	}
	.on i {
		border: 0;
		background: var(--ca-semantic-success);
	}
</style>
