<!--
	The message box (contract §5). The draft and its pictures survive a restart; `/` lists commands, `@` files, the up
	arrow walks what was sent. While the agent works, Enter steers the running turn where the engine can (the primary modifier with Enter
	queues for after), else Enter queues; the line under the box says which before the key is pressed. Stop and Escape
	stop. A signed-out engine or a read-only conversation is said above the box, with the way out, before anything is sent.
-->
<script lang="ts" module>
	import type { Attachment as Held } from "./draft.ts";

	const asDataUrls = (files: File[]): Promise<Held[]> =>
		Promise.all(
			files
				.filter((file) => file.type.startsWith("image/"))
				.map(
					(file) =>
						new Promise<Held>((done, failed) => {
							const reader = new FileReader();
							reader.onload = () =>
								done({ id: crypto.randomUUID(), name: file.name, url: reader.result as string });
							reader.onerror = () => failed(reader.error);
							reader.readAsDataURL(file);
						}),
				),
		);
</script>

<script lang="ts">
	import { ArrowUp, ImagePlus, Square, X } from "@lucide/svelte";
	import { Button } from "@codeatlasdev/ui";
	import { onDestroy, tick, untrack, type ComponentProps, type Snippet } from "svelte";
	import { toast } from "@codeatlasdev/ui";
	import ComposerMenu from "./ComposerMenu.svelte";
	import { pushHistory } from "./composer.ts";
	import {
		isPoint,
		keepUsed,
		ownIn,
		painted,
		rowsFor,
		usedNames,
		wordAt,
		written,
		type Command,
		type Own,
		type Point,
		type Row,
	} from "./menu.ts";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import ContextRing from "./ContextRing.svelte";
	import ModelPicker from "./ModelPicker.svelte";
	import { hydrateDraft, loadDraft, saveDraft, type Attachment, type Draft } from "./draft.ts";
	import type { Queued } from "./queue.ts";
	import QueueCards from "./QueueCards.svelte";

	export interface Blocked {
		title: string;
		action?: string | undefined;
		/** Nothing can be sent for now; the box still takes a draft. */
		held?: boolean;
		onaction?: (() => void) | undefined;
		/** Nothing can be sent at all (read-only from cache). */
		readOnly?: boolean | undefined;
	}

	let {
		draftKey,
		name,
		working = false,
		answering = false,
		blocked,
		queue = [],
		paused = false,
		stopped = false,
		commands = [],
		own: placed = [],
		engine,
		note,
		files = [],
		points = [],
		onpoint,
		context,
		models,
		pills,
		onsend,
		onstop,
		onqueue,
		onedit,
		pictures: takesPictures = true,
		onsendnow,
		onsteer,
		onresume,
		placeholder: words,
		above,
		onkey,
		oninput,
		accept = asDataUrls,
		ondraft,
		says,
		busy,
		onescape,
	}: {
		/** The conversation the draft belongs to. */
		draftKey: string;
		/** Who is written to, when it is someone (a crewmate). */
		name?: string | undefined;
		working?: boolean;
		/** A question waits: what is written answers it. */
		answering?: boolean;
		blocked?: Blocked | undefined;
		queue?: Queued[];
		paused?: boolean;
		stopped?: boolean | undefined;
		/** What the engine starts with `/`. */
		commands?: Command[];
		/** What Atlas itself does with `/`, whatever the engine. */
		own?: Own[];
		/** Whose commands they are, by name. */
		engine?: string | undefined;
		/** What the list of commands still lacks, said at its end. */
		note?: string | undefined;
		files?: string[];
		/** What else `@` points at. */
		points?: Point[];
		/** `@` was typed: what it lists is about to be read. */
		onpoint?: (() => void) | undefined;
		context?: { used: number; max: number } | undefined;
		/** The engine and model picker, when the place has a list to show. */
		models?: ComponentProps<typeof ModelPicker> | undefined;
		/** The place's other pickers (permission mode), each only when the engine reports it. */
		pills?: Snippet | undefined;
		/** Sends, or queues while working. A rejection keeps the words in the box. */
		/** `picked`: the options whose numbers were written, for an open question. */
		onsend: (text: string, images: Attachment[], picked?: string[]) => unknown;
		onstop?: (() => void) | undefined;
		onqueue?: ((queue: Queued[]) => void) | undefined;
		/** Takes a queued message out to be changed, and answers its pictures. A rejection leaves the box alone. */
		onedit?: ((q: Queued) => Promise<Attachment[]>) | undefined;
		/** False where the engine takes no pictures. */
		pictures?: boolean | undefined;
		/** Only where the engine can be steered. */
		onsendnow?: ((q: Queued) => void) | undefined;
		/** Adds what is written to the running turn. Only where the engine can be steered. */
		onsteer?: ((text: string, images: Attachment[]) => unknown) | undefined;
		onresume?: (() => void) | undefined;
		/** The place's own words for the empty box. */
		placeholder?: string | undefined;
		/** Inside the composer, over the box. */
		above?: Snippet | undefined;
		/** Asked about every key first; `true` takes it. */
		onkey?: ((e: KeyboardEvent) => boolean) | undefined;
		oninput?: ((text: string) => void) | undefined;
		/** What of the picked, pasted or dropped files to attach: the place validates and limits. */
		accept?: ((files: File[], held: Attachment[]) => Promise<Attachment[]>) | undefined;
		/** The draft, whenever it changes: a place that keeps it elsewhere. */
		ondraft?: ((draft: Draft) => void) | undefined;
		/** What Enter does with what is written now, when it is not the usual: the button and the line under say it. */
		says?: ((text: string, pictures: number) => string | undefined) | undefined;
		/** What becomes of a message sent while it works, in the place's words, where it is not simply queued. */
		busy?: string | undefined;
		/** Closes what the place has open over the box; `false`: nothing is, and Escape stops the turn. */
		onescape?: (() => boolean) | undefined;
	} = $props();

	// Read again only for another conversation: a place may rebuild the props at any moment, and what was just sent is
	// still in storage until the box's own effect runs.
	const key = $derived(draftKey);
	const held = $derived(loadDraft(key));
	let text = $derived(held.text);
	let images = $derived(held.images);
	let box = $state<HTMLTextAreaElement>();
	let behind = $state<HTMLElement>();
	let picker = $state<HTMLInputElement>();
	let dismissed = $state("");
	let history: string[] = [];
	let recalled = -1;
	let gone = false;
	onDestroy(() => (gone = true));
	const listId = $props.id();
	/** A stored draft names its pictures before their bytes are read back. */
	const loading = $derived(images.some((i) => !i.url));

	let modelPicker = $state<ModelPicker>();
	/** The place's own commands, and the box's where the place has any: a crewmate is written to in words only. */
	const own = $derived<Own[]>([
		...placed,
		...(models && (placed.length || commands.length)
			? [{ name: "model", description: m.chat_menu_own_model(), run: () => modelPicker?.show() }]
			: []),
	]);
	/** Where the cursor is, and whether the box has the keys: the list is for the word being written. */
	let cursor = $state(0);
	let writing = $state(false);
	/** The commands taken lately, for the top of the list. */
	let used = $state.raw(usedNames());
	const look = () => (cursor = box?.selectionStart ?? text.length);
	const word = $derived(
		writing && text !== dismissed ? wordAt(text, Math.min(cursor, text.length)) : undefined,
	);
	const rows = $derived(word ? rowsFor(word, { commands, own, files, points, used }) : []);
	/** A name nothing answers to is said, and sent as it was written; after a command's argument there is nothing to say. */
	const listed = $derived(
		!!word && (rows.length > 0 || (word.opens && word.of === undefined && word.query !== "")),
	);
	const pointing = $derived(word?.mark === "@");
	$effect(() => {
		if (pointing) untrack(() => onpoint?.());
	});
	/** The first row again for every other word. */
	let at = $derived.by(() => (void [word?.from, word?.query], 0));
	const paths = $derived(new Set(files));
	const paint = $derived(painted(text, commands, own, (name) => paths.has(name) || isPoint(name, points)));
	const ready = $derived(
		!blocked?.readOnly && !blocked?.held && !loading && (text.trim() !== "" || images.length > 0),
	);
	/** Atlas's own command, written whole: it is done here and now, and nothing is sent. */
	const mine = $derived(images.length ? undefined : ownIn(text, own));
	const said = $derived(mine?.own.says ?? says?.(text, images.length));
	/** Enter reaches the running turn: not while a question waits or the card above has its own use for the words. */
	const steers = $derived(working && !answering && !said && !!onsteer);
	const placeholder = $derived(
		words ??
			(answering
				? m.chat_placeholder_answer()
				: working
					? steers
						? m.chat_steer_placeholder()
						: m.chat_placeholder_next()
					: name
						? m.chat_placeholder_to({ name })
						: m.chat_placeholder()),
	);

	$effect(() => {
		const of = key;
		if (!untrack(() => held.images.some((i) => !i.url))) return;
		void hydrateDraft(of).then((draft) => {
			if (gone || of !== key) return;
			const read = new Map(draft.images.map((i) => [i.id, i]));
			images = images.flatMap((i) => (i.url ? [i] : (read.get(i.id) ?? [])));
		});
	});

	$effect(() => {
		const draft = { text, images };
		saveDraft(draftKey, draft);
		// The place keeps the bytes: it is told once they are here.
		if (!loading) ondraft?.(draft);
	});

	const joined = (before: string, after: string) => [before, after].filter(Boolean).join("\n");
	/** Under an id of their own: two pictures of one box never share one. */
	const distinct = (incoming: Attachment[], there: Attachment[]) =>
		incoming.map((p) => (there.some((h) => h.id === p.id) ? { ...p, id: crypto.randomUUID() } : p));

	/** Words and pictures that come back to the conversation `of`: ahead of what is written there, replacing nothing. */
	function giveBack(of: string, words: string, pictures: Attachment[]) {
		if (!gone && of === key) {
			images = [...distinct(pictures, images), ...images];
			text = joined(words, text);
			return;
		}
		const draft = loadDraft(of);
		saveDraft(of, {
			text: joined(words, draft.text),
			images: [...distinct(pictures, draft.images), ...draft.images],
		});
	}

	async function put(value: string, to = value.length) {
		text = value;
		await tick();
		box?.focus();
		box?.setSelectionRange(to, to);
		look();
	}

	function take(row: Row) {
		if (!word || row.off) return;
		if (row.run) {
			void put(text.slice(0, word.from) + text.slice(word.to), word.from);
			return row.run();
		}
		if (word.mark === "/" && row.section !== "sub") used = keepUsed(row.label.slice(1));
		const next = written(text, word, row.put!);
		void put(next.text, next.cursor);
	}

	async function send(queued = false) {
		if (!ready) return;
		if (mine) {
			const { own, words } = mine;
			if (own.run) ((text = ""), own.run(words));
			else if (own.off) toast.info(own.off);
			return;
		}
		const deliver = steers && !queued ? onsteer! : onsend;
		const [of, sent, pictures] = [key, text.trim(), images];
		history = pushHistory(history, sent);
		recalled = -1;
		((text = ""), (images = []));
		try {
			await deliver(sent, pictures);
		} catch {
			// The place says why; the words are not lost.
			giveBack(of, sent, pictures);
		}
	}

	/** Pictures dropped, pasted, picked or taken from the conversation. */
	export async function attach(list: Iterable<File> | null | undefined) {
		const picked = [...(list ?? [])];
		if (!picked.length) return;
		if (!takesPictures) return void toast.error(m.chat_no_pictures());
		const of = key;
		const added = await accept(picked, images);
		if (!added.length) return;
		if (!gone && of === key) images = [...images, ...added];
		else giveBack(of, "", added);
	}

	/** The box's words and where the cursor is, for dictation. */
	export const read = () => ({
		value: text,
		start: box?.selectionStart ?? text.length,
		end: box?.selectionEnd ?? text.length,
		pictures: images.length,
	});
	export const write = (value: string, cursor = value.length) => put(value, cursor);
	/** A message sent before, back in the box ahead of what is being written. */
	export function prepend(before: string, pictures: Attachment[] = []) {
		giveBack(key, before, pictures);
		void put(text);
	}
	export const focus = () => box?.focus();
	/** A quote after what is written, ready for the person's words. */
	export const quote = (words: string) => put(`${text.trim() ? `${text.trimEnd()}\n\n` : ""}${words}\n\n`);

	async function edit(q: Queued) {
		const of = key;
		let pictures: Attachment[] = [];
		if (!onedit) onqueue?.(queue.filter((x) => x.id !== q.id));
		else
			try {
				pictures = await onedit(q);
			} catch {
				// The place says why; the message is still queued.
				return;
			}
		giveBack(of, q.text, pictures);
		if (!gone && of === key) void put(text);
	}

	/** A key of the open list; false: it is the box's. */
	function menuKey(e: KeyboardEvent): boolean {
		const row = rows[at];
		const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[e.key];
		if (e.key === "Escape") return (dismissed = text) !== "";
		if (!row || e.metaKey || e.ctrlKey || e.altKey) return false;
		if (step) {
			const to = at + step;
			// One step goes round; a page stops at the ends.
			at =
				Math.abs(step) === 1 ? (to + rows.length) % rows.length : Math.max(0, Math.min(rows.length - 1, to));
			return true;
		}
		if (e.key !== "Tab" && (e.key !== "Enter" || e.shiftKey)) return false;
		// Written whole, and it needs nothing more: Enter sends it.
		const whole = word?.mark === "/" && row.label === `/${word.query}` && !row.run && !row.off;
		if (e.key === "Enter" && whole && !/^<(?!optional)/.test(row.hint ?? "")) return false;
		take(row);
		return true;
	}

	function onkeydown(e: KeyboardEvent) {
		// WebKit says the Enter that confirms an input method's word only by its key code.
		if (e.isComposing || e.keyCode === 229) return;
		if (onkey?.(e)) return e.preventDefault();
		if (listed && menuKey(e)) return e.preventDefault();
		if (e.key === "Enter" && !e.shiftKey) {
			e.preventDefault();
			void send(primaryKey(e));
		} else if (e.key === "Escape" && onescape?.()) {
			e.preventDefault();
		} else if (e.key === "Escape" && working && onstop) {
			e.preventDefault();
			onstop();
		} else if (e.key === "ArrowUp" && (text === "" || recalled >= 0) && recalled + 1 < history.length) {
			e.preventDefault();
			void put(history[++recalled]!);
		} else if (e.key === "ArrowDown" && recalled >= 0) {
			e.preventDefault();
			void put(--recalled < 0 ? "" : history[recalled]!);
		}
	}
</script>

<div class="composer">
	{#if queue.length}
		<QueueCards
			{queue}
			{paused}
			{stopped}
			{onsendnow}
			{onresume}
			onchange={(q) => onqueue?.(q)}
			onedit={(q) => void edit(q)}
		/>
	{/if}
	{#if blocked}
		<div class="blocked" role="status">
			<span>{blocked.title}</span>
			{#if blocked.action && blocked.onaction}<Button size="sm" onclick={blocked.onaction}
					>{blocked.action}</Button
				>{/if}
		</div>
	{/if}
	{@render above?.()}
	<div class="atlas-field box">
		{#if listed && word}
			<ComposerMenu
				id={listId}
				{word}
				{rows}
				{at}
				{engine}
				note={word.opens ? note : undefined}
				onat={(i) => (at = i)}
				onpick={take}
			/>
		{/if}
		{#if images.length}
			<div class="images">
				{#each images as image (image.id)}
					<span class="thumb">
						<img src={image.url || undefined} alt={image.name} />
						<button
							type="button"
							aria-label={m.chat_remove_image()}
							title={m.chat_remove_image()}
							onclick={() => (images = images.filter((x) => x.id !== image.id))}><X size={11} /></button
						>
					</span>
				{/each}
			</div>
		{/if}
		<div class="write">
			<!-- Behind the letters: a mark on what the engine will take as a command, a skill or a file. -->
			<div class="paint" aria-hidden="true" bind:this={behind}>
				{#each paint.runs as run, i (i)}{#if run.token}<mark>{run.text}</mark
						>{:else}{run.text}{/if}{/each}{#if paint.hint}<span class="hint">{paint.hint}</span>{/if}
			</div>
			<textarea
				bind:this={box}
				bind:value={text}
				rows="1"
				{placeholder}
				aria-label={placeholder}
				aria-autocomplete="list"
				aria-controls={listed ? listId : undefined}
				aria-activedescendant={rows.length ? `${listId}-${at}` : undefined}
				{onkeydown}
				onkeyup={look}
				onclick={look}
				onfocus={() => (look(), (writing = true))}
				onblur={() => (writing = false)}
				onscroll={() => behind && (behind.scrollTop = box!.scrollTop)}
				oninput={() => {
					// Edited, it is a draft again and not a message recalled.
					recalled = -1;
					writing = true;
					look();
					oninput?.(box!.value);
				}}
				onpaste={(e) => attach(e.clipboardData?.files)}
				ondrop={(e) => {
					if (!e.dataTransfer?.files.length) return;
					e.preventDefault();
					attach(e.dataTransfer.files);
				}}></textarea>
		</div>
		<div class="bar">
			{#if takesPictures}
				<input
					bind:this={picker}
					type="file"
					accept="image/*"
					multiple
					hidden
					onchange={(e) => attach(e.currentTarget.files)}
				/>
				<button
					type="button"
					class="round"
					aria-label={m.chat_attach()}
					title={m.chat_attach()}
					onclick={() => picker?.click()}><ImagePlus size={15} /></button
				>
			{/if}
			{#if models}<ModelPicker {...models} bind:this={modelPicker} />{/if}
			{@render pills?.()}
			<!-- Together at the right, also on a line of their own in a narrow pane. -->
			<div class="end">
				{#if context}<ContextRing {...context} />{/if}
				{#if working && onstop}
					<button
						type="button"
						class="round stop"
						aria-label={m.chat_stop()}
						title={m.chat_stop()}
						onclick={onstop}><Square size={12} fill="currentColor" /></button
					>
				{/if}
				{#if !working || ready}
					<button
						type="button"
						class="round send"
						aria-label={said ?? (steers ? m.chat_steer_send() : m.chat_send())}
						title={said ?? (steers ? m.chat_steer_send() : m.chat_send())}
						aria-disabled={!ready}
						onclick={() => (ready ? void send() : box?.focus())}><ArrowUp size={15} /></button
					>
				{/if}
			</div>
		</div>
	</div>
	<div class="under">
		{said ??
			(working
				? `${steers ? m.chat_steer_hint({ key: kbd("cmd-enter") }) : (busy ?? m.chat_send_queues())} · ${m.chat_stop_hint({ key: m.common_keys_escape() })}`
				: m.chat_send_hint())}
	</div>
</div>

<style>
	.composer {
		display: flex;
		flex: none;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	.box {
		position: relative;
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 8px 8px 6px;
		border-radius: var(--ca-radius-xl);
	}
	.write {
		position: relative;
		display: flex;
	}
	/* One over the other, letter by letter: the same font, room and breaks. */
	.paint,
	textarea {
		width: 100%;
		min-width: 0;
		max-height: 200px;
		box-sizing: border-box;
		padding: 2px 8px;
		font: inherit;
		font-size: 14px;
		line-height: 1.5;
		white-space: pre-wrap;
		overflow-wrap: break-word;
	}
	.paint {
		position: absolute;
		inset: 0;
		overflow: hidden;
		color: transparent;
		pointer-events: none;
	}
	.paint mark {
		border-radius: 4px;
		background: color-mix(in oklab, var(--chat-accent, var(--ca-brand-main)) 20%, transparent);
		color: transparent;
		box-shadow: 0 0 0 1.5px color-mix(in oklab, var(--chat-accent, var(--ca-brand-main)) 20%, transparent);
	}
	.paint .hint {
		color: var(--ca-text-secondary);
	}
	textarea {
		position: relative;
		field-sizing: content;
		border: 0;
		outline: none;
		resize: none;
		background: none;
		color: var(--ca-text-primary);
	}
	.bar {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 6px;
		min-width: 0;
	}
	.end {
		display: flex;
		align-items: center;
		gap: 6px;
		margin-left: auto;
	}
	.round {
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		padding: 0;
		border: 0;
		border-radius: 50%;
		background: none;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.round:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.round.send,
	.round.stop {
		background: var(--chat-accent);
		color: var(--ca-surface-base);
	}
	.round.send[aria-disabled="true"] {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-secondary);
	}
	.under {
		padding: 0 12px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.blocked {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px 12px;
		border-radius: 12px;
		border: 1px solid color-mix(in oklab, var(--ca-semantic-warning) 55%, transparent);
		background: color-mix(in oklab, var(--ca-semantic-warning) 8%, var(--ca-surface-raised));
		font-size: 13px;
	}
	.images {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
		padding: 0 4px;
	}
	.thumb {
		position: relative;
	}
	.thumb img {
		display: block;
		width: 56px;
		height: 56px;
		object-fit: cover;
		border-radius: 10px;
	}
	.thumb button {
		position: absolute;
		top: -4px;
		right: -4px;
		display: grid;
		place-items: center;
		width: 18px;
		height: 18px;
		padding: 0;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 50%;
		background: var(--ca-surface-raised);
		color: var(--ca-text-primary);
		cursor: default;
	}
</style>
