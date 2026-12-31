<!--
	What `/` and `@` offer, over the box: everything there is in sections, or the best answers to what is typed, with the
	whole of the row under the cursor beside it (under it in a narrow pane). The box keeps the focus and has the keys.
-->
<script lang="ts">
	import { BookOpen, Clock, GitCompare, Plug, ScrollText, SquareSlash } from "@lucide/svelte";
	import AgentLogo from "#lib/components/AgentLogo.svelte";
	import { highlight } from "#lib/fuzzy.ts";
	import { m } from "#lib/i18n/m.ts";
	import { overBox } from "#lib/shell/cornerClear.ts";
	import { fileIcon } from "#lib/icons.ts";
	import { grouped, type Row, type Section, type Word } from "./menu.ts";

	let {
		id,
		word,
		rows,
		at,
		engine,
		note,
		onat,
		onpick,
	}: {
		id: string;
		word: Word;
		rows: readonly Row[];
		/** The row under the cursor. */
		at: number;
		/** Whose commands these are. */
		engine?: string | undefined;
		/** What is still missing from the list, in the place's words. */
		note?: string | undefined;
		onat: (at: number) => void;
		onpick: (row: Row) => void;
	} = $props();

	const HEADS: Record<Section, () => string> = {
		recent: () => m.chat_menu_recent(),
		atlas: () => "Atlas",
		command: () => (engine ? m.chat_menu_engine({ engine }) : m.chat_menu_commands()),
		skill: () => m.chat_menu_skills(),
		prompt: () => m.chat_menu_prompts(),
		sub: () => m.chat_menu_subs({ command: `/${word.of}` }),
		file: () => m.chat_menu_files(),
		change: () => m.chat_menu_changes(),
		session: () => m.chat_menu_sessions(),
		service: () => m.chat_menu_services(),
		server: () => m.chat_menu_servers(),
	};
	const ICONS = {
		recent: Clock,
		atlas: SquareSlash,
		command: SquareSlash,
		skill: BookOpen,
		prompt: Plug,
		sub: SquareSlash,
		change: GitCompare,
		session: Clock,
		service: ScrollText,
		server: Plug,
	};

	const searched = $derived(word.query !== "" && word.of === undefined);
	const groups = $derived(grouped(rows, searched));
	const row = $derived(rows[at]);
	/** A name's own letters that were typed; a path is searched by its last part first. */
	const parts = (r: Row) =>
		highlight(searched ? word.query : "", r.section === "file" ? base(r.label) : r.label);
	const base = (path: string) => path.slice(path.lastIndexOf("/") + 1);
	const dir = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf("/")));
	const whose = (r: Row) =>
		r.from === "yours" ? m.chat_menu_yours() : r.from === "project" ? m.chat_menu_project() : r.from;

	let list = $state<HTMLElement>();
	$effect(() => {
		void rows;
		list?.querySelector(`#${CSS.escape(`${id}-${at}`)}`)?.scrollIntoView({ block: "nearest" });
	});
</script>

<!-- A press here never takes the focus from the box. -->
<div
	class="menu"
	class:short={word.of !== undefined}
	role="presentation"
	onpointerdown={(e) => e.preventDefault()}
	{@attach overBox}
>
	<div {id} class="rows" role="listbox" aria-label={m.chat_suggestions()} bind:this={list}>
		{#each groups as group (group.section ?? "found")}
			{#if group.section}
				<p class="head" role="presentation">
					<span>{HEADS[group.section]()}</span><span class="count">{group.rows.length}</span>
				</p>
			{/if}
			{#each group.rows as r (r.id)}
				{@const i = rows.indexOf(r)}
				<button
					type="button"
					role="option"
					tabindex="-1"
					id="{id}-{i}"
					class:at={i === at}
					class:off={!!r.off}
					aria-selected={i === at}
					aria-disabled={!!r.off}
					onpointermove={() => i !== at && onat(i)}
					onclick={() => onpick(r)}
				>
					<span class="icon" aria-hidden="true">
						{#if r.section === "file"}
							<!-- eslint-disable-next-line svelte/no-at-html-tags -- our own icon set -->
							{@html fileIcon(base(r.label))}
						{:else if r.agent}
							<AgentLogo agent={r.agent} size={14} />
						{:else}
							{@const Icon = ICONS[r.section]}
							<Icon size={14} />
						{/if}
					</span>
					<span class="name"
						>{#each parts(r) as part, k (k)}{#if part.hit}<mark>{part.text}</mark
								>{:else}{part.text}{/if}{/each}</span
					>
					{#if r.section === "file"}
						<span class="detail">{dir(r.label)}</span>
					{:else}
						<span class="detail">{r.off ?? r.detail ?? ""}</span>
						{#if whose(r)}<span class="from">{whose(r)}</span>{/if}
					{/if}
				</button>
			{/each}
		{:else}
			<p class="none">
				{word.mark === "@"
					? m.chat_menu_no_file({ query: word.query })
					: m.chat_menu_none({ query: `/${word.query}` })}
			</p>
		{/each}
		{#if note && !searched}<p class="none">{note}</p>{/if}
	</div>
	{#if row && row.section !== "file"}
		<div class="about" aria-hidden="true">
			<strong>{row.label}</strong>
			{#if row.hint}<code>{row.hint}</code>{/if}
			{#if row.off}<p class="why">{row.off}</p>{/if}
			{#if row.detail}<p>{row.detail}</p>{/if}
			{#if row.subs?.length}
				<ul>
					{#each row.subs as sub (sub.name)}
						<li><b>{sub.name}</b> {sub.description ?? ""}</li>
					{/each}
				</ul>
			{/if}
			{#if row.aliases?.length && word.mark === "/"}
				<p class="also">{m.chat_menu_also({ names: row.aliases.map((a) => `/${a}`).join(", ") })}</p>
			{/if}
		</div>
	{/if}
</div>

<style>
	.menu {
		container-type: inline-size;
		display: flex;
		flex-direction: column;
		position: absolute;
		z-index: 5;
		right: 0;
		bottom: calc(100% + 6px);
		left: 0;
		/* One height while it is open: neither a letter more nor a list that arrives moves a row. */
		height: min(360px, 46vh);
		box-sizing: border-box;
		overflow: hidden;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 14px;
		background: var(--ca-surface-raised);
		box-shadow:
			0 18px 48px -12px rgb(0 0 0 / 0.38),
			0 4px 14px -4px rgb(0 0 0 / 0.2);
		font-size: 13px;
		animation: rise 120ms var(--ease);
	}
	.menu.short {
		height: auto;
		max-height: min(360px, 46vh);
	}
	@keyframes rise {
		from {
			opacity: 0;
			transform: translateY(4px);
		}
	}
	.rows {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
		overscroll-behavior: contain;
		padding: 0 6px 6px;
		scroll-padding: 28px 0 6px;
	}
	.head {
		position: sticky;
		top: 0;
		z-index: 1;
		display: flex;
		justify-content: space-between;
		gap: 8px;
		margin: 0 -6px;
		padding: 8px 14px 4px;
		background: var(--ca-surface-raised);
		font-size: 11.5px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
	.head span:first-child {
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.count {
		flex: none;
		font-weight: 400;
		font-variant-numeric: tabular-nums;
	}
	.rows > button:first-child {
		margin-top: 6px;
	}
	button {
		display: flex;
		align-items: center;
		gap: 8px;
		width: 100%;
		min-width: 0;
		height: 30px;
		padding: 0 8px;
		border: 0;
		border-radius: 8px;
		background: none;
		font: inherit;
		text-align: left;
		color: var(--ca-text-primary);
		cursor: default;
	}
	button.at {
		background: var(--ca-vibrancy-fill);
	}
	button.off .name {
		color: var(--ca-text-secondary);
	}
	.icon {
		display: grid;
		flex: none;
		place-items: center;
		width: 16px;
		height: 16px;
		color: var(--ca-text-secondary);
	}
	.icon :global(svg) {
		max-width: 16px;
		max-height: 16px;
	}
	.name {
		flex: 0 1 auto;
		min-width: 0;
		max-width: 70%;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-weight: 500;
	}
	mark {
		background: none;
		color: var(--chat-accent, var(--ca-brand-main));
		font-weight: 700;
	}
	.detail {
		flex: 1 1 0;
		min-width: 0;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		color: var(--ca-text-secondary);
	}
	.from {
		flex: 0 1 auto;
		min-width: 0;
		max-width: 30%;
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.none {
		margin: 0;
		padding: 10px 8px 6px;
		overflow-wrap: anywhere;
		color: var(--ca-text-secondary);
	}
	.about {
		display: flex;
		flex: none;
		flex-direction: column;
		gap: 4px;
		/* Whole lines and never a piece of one; what is longer scrolls. */
		max-height: 34%;
		overflow-y: auto;
		box-sizing: border-box;
		padding: 8px 14px 10px;
		border-top: 0.5px solid var(--ca-outline-subtle);
		overflow-wrap: anywhere;
		line-height: 1.45;
		color: var(--ca-text-secondary);
	}
	.about strong {
		color: var(--ca-text-primary);
	}
	.about p,
	.about ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.about code {
		font-family: var(--mono);
		font-size: 12px;
	}
	.about b {
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.why {
		color: var(--ca-semantic-warning);
	}
	.also {
		font-size: 12px;
	}
	/* Room for both: the list keeps its names, the row under the cursor is told whole beside it. */
	@container (min-width: 620px) {
		.about {
			position: absolute;
			top: 0;
			right: 0;
			bottom: 0;
			width: 44%;
			max-height: none;
			box-sizing: border-box;
			overflow-y: auto;
			padding: 12px 14px;
			border-top: 0;
			border-left: 0.5px solid var(--ca-outline-subtle);
		}
		.rows:has(+ .about) {
			margin-right: 44%;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.menu {
			animation: none;
		}
	}
</style>
