<script lang="ts">
	/**
	 * "What's new in the Crew": the headlines of the versions since the one last seen, each with the one thing to try and,
	 * where a screen exists, **Show me** (a deep link, not a tour). The state lives in `whatsNew` (`open()` fixes what the page
	 * shows); the lines come from the news bundled with the app, in the display language, so the page works offline.
	 */
	import { Button, Drawer } from "@codeatlasdev/ui";
	import Art from "#lib/art/Art.svelte";
	import { appLocale } from "#lib/i18n/locale.svelte.ts";
	import { canShow, lineIn, type NewsRelease } from "#lib/crew/news.ts";
	import { showMe } from "#lib/crew/newsShow.ts";
	import { whatsNew } from "#lib/crew/whatsNew.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { dateOf } from "#lib/updates.ts";
	import { renderNote } from "#lib/viewers/markdown.ts";

	const view = $derived(whatsNew.view);
	const locale = $derived(appLocale());
	/** The blocks to draw, newest first: the unseen versions, else the last release with something to try; a development build's next release leads. */
	const blocks = $derived(
		view
			? [
					...(view.next ? [view.next] : []),
					...(view.releases.length ? view.releases : view.latest ? [view.latest] : []),
				]
			: [],
	);

	function go(id: string) {
		whatsNew.close();
		// Opened from Settings, which would cover what is shown.
		updates.open = false;
		showMe(id);
	}

	/** A line is changelog markdown (code spans); `renderNote` makes it inline HTML with raw HTML as text. */
	const html = (text: string) => renderNote(text);
	const heading = (r: NewsRelease) =>
		r.version === "unreleased" ? m.settings_updates_whats_new_crew_news_next() : r.version;
</script>

<Drawer
	open={whatsNew.pageOpen}
	side="right"
	width="520px"
	title={m.crew_workspace_sidebar_footer_whats_new()}
	onOpenChange={(o) => !o && whatsNew.close()}
>
	<div class="sheet">
		<div class="scroll" role="region" aria-label={m.settings_updates_whats_new_region_aria()}>
			{#if view}
				{#if view.upToDate}
					<div class="state">
						<Art scene="update-done" />
						<b>{m.settings_updates_whats_new_crew_news_up_to_date()}</b>
						<p>
							{view.latest && view.since
								? m.settings_updates_whats_new_crew_news_up_to_date_body({ version: view.since })
								: m.settings_updates_whats_new_crew_news_none()}
						</p>
					</div>
				{:else if view.since}
					<p class="since">{m.settings_updates_whats_new_crew_news_since({ version: view.since })}</p>
				{/if}

				{#each blocks as r (r.version)}
					<section class="release" aria-label={heading(r)}>
						<header>
							<h2 class="num">{heading(r)}</h2>
							{#if r.date}<time>{dateOf(r.date)}</time>{/if}
						</header>
						<ul>
							{#each r.entries as e (e.id)}
								<li>
									<h3 class="title">{lineIn(e.title, locale)}</h3>
									<p class="try ca-selectable">
										<span class="label">{m.settings_updates_whats_new_crew_news_try()}</span>
										{@html html(lineIn(e.try, locale))}
									</p>
									{#if canShow(e.show, "desktop")}
										<Button
											variant="glass"
											size="sm"
											aria-label={m.settings_updates_whats_new_crew_news_show_me_aria({
												title: lineIn(e.title, locale),
											})}
											onclick={() => go(e.show!)}
										>
											{m.settings_updates_whats_new_crew_news_show_me()}
										</Button>
									{/if}
								</li>
							{/each}
						</ul>
					</section>
				{/each}
			{/if}
		</div>
		<footer>
			<Button variant="glass" onclick={() => whatsNew.openFullNotes()}>
				{m.settings_updates_whats_new_crew_news_all_changes()}
			</Button>
			<Button onclick={() => whatsNew.close()}>{m.common_action_done()}</Button>
		</footer>
	</div>
</Drawer>

<style>
	.sheet {
		display: flex;
		flex-direction: column;
		height: 100%;
		min-height: 0;
	}
	.scroll {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		padding: 2px 4px 20px 2px;
	}
	.since {
		margin: 0 0 14px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.release + .release {
		margin-top: 22px;
		padding-top: 18px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
	header {
		display: flex;
		align-items: baseline;
		gap: 10px;
		margin-bottom: 10px;
	}
	.num {
		margin: 0;
		font-size: 17px;
		font-weight: 700;
		font-variant-numeric: tabular-nums;
		letter-spacing: -0.02em;
		white-space: nowrap;
	}
	time {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	ul {
		display: grid;
		gap: 16px;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: grid;
		justify-items: start;
		gap: 6px;
	}
	.title {
		margin: 0;
		font-size: 13.5px;
		font-weight: 650;
		line-height: 1.3;
		overflow-wrap: anywhere;
	}
	.try {
		margin: 0;
		font-size: 12.5px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.try :global(code) {
		font-family: var(--mono);
		font-size: 11.5px;
	}
	.label {
		margin-right: 4px;
		font-weight: 650;
		color: var(--ca-brand-main);
	}
	.state {
		display: grid;
		justify-items: center;
		gap: 8px;
		padding: 36px 16px 28px;
		text-align: center;
		color: var(--ca-text-secondary);
	}
	.state b {
		color: var(--ca-text-primary);
		font-size: 14px;
	}
	.state p {
		margin: 0;
		max-width: 38ch;
		font-size: 12.5px;
	}
	footer {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 6px;
		padding-top: 12px;
		border-top: 0.5px solid var(--ca-outline-subtle);
	}
</style>
