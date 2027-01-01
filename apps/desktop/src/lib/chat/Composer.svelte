<!--
	The message box (contract §5). The draft and its pictures survive a restart; `/` lists commands, `@` files, the up
	arrow walks what was sent. While the agent works, Enter steers the running turn where the engine can (the primary modifier with Enter
	queues for after), else Enter queues; the line under the box says which before the key is pressed. Stop and Escape
	stop. A signed-out engine or a read-only conversation is said above the box, with the way out, before anything is sent.
-->
<script lang="ts">
	import { ArrowUp, Paperclip, Square, X } from "@lucide/svelte";
	import { Button, Dialog, toast } from "@codeatlasdev/ui";
	import { onDestroy, tick, untrack, type ComponentProps, type Snippet } from "svelte";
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
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { kbd, primaryKey } from "#lib/keys.ts";
	import ContextRing from "./ContextRing.svelte";
	import ModelPicker from "./ModelPicker.svelte";
	import { hydrateDraft, loadDraft, saveDraft, type Attachment, type Draft } from "./draft.ts";
	import FileChip from "./FileChip.svelte";
	import { chips, cutFiles, pastedPaths, withFiles } from "./files.ts";
	import type { Queued } from "./queue.ts";
	import { asDataUrls } from "./asPictures.ts";
	import { clipboardFiles, exists, pickFiles, pictureAt } from "./reach.ts";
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
		place,
		onkey,
		oninput,
		accept = asDataUrls,
		nolinks,
		onfile,
		ondraft,
		says,
		busy,
		onescape,
		past,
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
		/** The first line inside the box: where what is written will work. */
		place?: Snippet | undefined;
		/** Asked about every key first; `true` takes it. */
		onkey?: ((e: KeyboardEvent) => boolean) | undefined;
		oninput?: ((text: string) => void) | undefined;
		/** What of the picked, pasted or dropped files to attach: the place validates and limits. */
		accept?: ((files: File[], held: Attachment[]) => Promise<Attachment[]>) | undefined;
		/** Why a file of this computer that is no picture cannot be sent from here. Absent: it is linked where it is. */
		nolinks?: string | undefined;
		/** Opens a linked file. */
		onfile?: ((path: string) => void) | undefined;
		/** The draft, whenever it changes: a place that keeps it elsewhere. */
		ondraft?: ((draft: Draft) => void) | undefined;
		/** What Enter does with what is written now, when it is not the usual: the button and the line under say it. */
		says?: ((text: string, pictures: number) => string | undefined) | undefined;
		/** What becomes of a message sent while it works, in the place's words, where it is not simply queued. */
		busy?: string | undefined;
		/** Closes what the place has open over the box; `false`: nothing is, and Escape stops the turn. */
		onescape?: (() => boolean) | undefined;
		/** What was said in the conversation, newest first: the up arrow goes through it. */
		past?: (() => string[]) | undefined;
	} = $props();

	// Read again only for another conversation: a place may rebuild the props at any moment, and what was just sent is
	// still in storage until the box's own effect runs.
	const key = $derived(draftKey);
	const held = $derived.by(() => {
		const draft = loadDraft(key);
		return { ...draft, ...cutFiles(draft.text) };
	});
	let text = $derived(held.text);
	let images = $derived(held.images);
	/** The files linked, by their whole path: chips here, lines after the words on the wire. */
	let linked = $derived(held.files);
	const whole = $derived(withFiles(text, linked));
	/** The picture open large. */
	let seeing = $state<Attachment>();
	let box = $state<HTMLTextAreaElement>();
	let behind = $state<HTMLElement>();
	let dismissed = $state("");
	let history: string[] = [];
	let recalled = -1;
	/** Files being read into the box, and the Enter that waits for them. */
	let reading = $state(0);
	let asked = $state<{ of: string; queued: boolean }>();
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
		!blocked?.readOnly &&
			!blocked?.held &&
			!loading &&
			(text.trim() !== "" || images.length > 0 || linked.length > 0),
	);
	/** Atlas's own command, written whole: it is done here and now, and nothing is sent. */
	const mine = $derived(images.length || linked.length ? undefined : ownIn(text, own));
	const empty = $derived(!text.trim() && !images.length && !linked.length);
	/** What waits since a stop or a failure: Enter on nothing written lets it go. */
	const resumes = $derived(
		empty && paused && !working && !answering && !blocked && !!onresume && queue.length > 0,
	);
	const said = $derived(
		mine?.own.says ??
			says?.(whole, images.length) ??
			(asked?.of === key ? m.chat_send_reading() : resumes ? m.chat_queue_resume_hint() : undefined),
	);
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
		const draft = { text: whole, images };
		saveDraft(draftKey, draft);
		// The place keeps the bytes: it is told once they are here.
		if (!loading) ondraft?.(draft);
	});

	const joined = (before: string, after: string) => [before, after].filter(Boolean).join("\n");
	/** Under an id of their own: two pictures of one box never share one. */
	const distinct = (incoming: Attachment[], there: Attachment[]) =>
		incoming.map((p) => (there.some((h) => h.id === p.id) ? { ...p, id: crypto.randomUUID() } : p));

	/** Words and pictures that come back to the conversation `of`: ahead of what is written there, replacing nothing. */
	function giveBack(of: string, message: string, pictures: Attachment[]) {
		const back = cutFiles(message);
		if (!gone && of === key) {
			images = [...distinct(pictures, images), ...images];
			linked = [...new Set([...back.files, ...linked])];
			text = joined(back.text, text);
			return;
		}
		const draft = loadDraft(of);
		const there = cutFiles(draft.text);
		saveDraft(of, {
			text: withFiles(joined(back.text, there.text), [...new Set([...back.files, ...there.files])]),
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

	/** Reads files into the box. An Enter pressed meanwhile sends once they are in, not if one could not be taken. */
	async function reads<T>(work: () => Promise<T>): Promise<T> {
		const held = images.length + linked.length;
		reading++;
		try {
			return await work();
		} finally {
			if (!--reading && asked) {
				const { of, queued } = asked;
				asked = undefined;
				if (!gone && of === key && images.length + linked.length > held) void send(queued);
			}
		}
	}

	async function send(queued = false) {
		if (reading && !blocked?.readOnly && !blocked?.held) return void (asked = { of: key, queued });
		if (resumes) return onresume!();
		if (!ready) return;
		if (mine) {
			const { own, words } = mine;
			if (own.run) ((text = ""), own.run(words));
			else if (own.off) toast.info(own.off);
			return;
		}
		const deliver = steers && !queued ? onsteer! : onsend;
		const [of, sent, pictures] = [key, withFiles(text.trim(), linked), images];
		if (sent) history = pushHistory(history, sent);
		recalled = -1;
		((text = ""), (images = []), (linked = []));
		try {
			await deliver(sent, pictures);
		} catch {
			// The place says why; the words are not lost.
			giveBack(of, sent, pictures);
		}
	}

	/** Pictures dropped, pasted or taken from the conversation. */
	export const attach = (list: Iterable<File> | null | undefined) => reads(() => attached(list));
	async function attached(list: Iterable<File> | null | undefined) {
		const picked = [...(list ?? [])];
		if (!picked.length) return;
		if (!takesPictures) return void toast.error(m.chat_no_pictures());
		// Bytes with no path: there is nothing to link.
		if (accept === asDataUrls && !picked.some((f) => f.type.startsWith("image/")))
			return void toast.error(m.chat_file_only_pictures());
		const of = key;
		const added = await accept(picked, images);
		if (!added.length) return;
		if (!gone && of === key) images = [...images, ...added];
		else giveBack(of, "", added);
	}

	/**
	 * Files by their path, from any folder: a picture goes with the message, anything else is linked where it is.
	 * `there`: the path is one of the conversation's own computer.
	 */
	export const link = (paths: readonly string[], there = false) => reads(() => linkedTo(paths, there));
	async function linkedTo(paths: readonly string[], there: boolean) {
		const of = key;
		const read = await Promise.all(
			paths.map(async (path) => ({ path, picture: takesPictures ? await pictureAt(path) : undefined })),
		);
		await attached(read.flatMap((r) => r.picture ?? []));
		const others = read.filter((r) => !r.picture).map((r) => r.path);
		if (!others.length) return;
		if (nolinks && !there) return void toast.error(nolinks);
		if (!gone && of === key) linked = [...new Set([...linked, ...others])];
		else giveBack(of, withFiles("", others), []);
	}

	async function choose() {
		try {
			await link(await pickFiles());
		} catch (e) {
			toast.error(errText(e));
		}
		box?.focus();
	}

	/** Written as if typed, so that undo takes it back. */
	function insert(words: string) {
		box?.focus();
		if (document.execCommand?.("insertText", false, words)) return;
		const [from, to] = [box?.selectionStart ?? text.length, box?.selectionEnd ?? text.length];
		void put(text.slice(0, from) + words + text.slice(to), from + words.length);
	}

	function onpaste(e: ClipboardEvent) {
		const files = [...(e.clipboardData?.files ?? [])];
		const words = e.clipboardData?.getData("text/plain") ?? "";
		if (files.length) {
			// A spreadsheet or a document adds a picture of the words: the words are what was copied. A file manager
			// adds the files' names or paths, which are never wanted as words.
			if (words.trim() && !files.some((f) => f.name && words.includes(f.name))) return;
			e.preventDefault();
			void reads(async () => {
				const paths = await clipboardFiles();
				await (paths.length ? linkedTo(paths, false) : attached(files));
			});
			return;
		}
		const paths = nolinks ? [] : pastedPaths(words);
		if (!paths.length) return;
		e.preventDefault();
		void reads(async () => {
			const there = await Promise.all(paths.map(exists));
			if (there.every(Boolean)) await linkedTo(paths, false);
			else insert(words);
		});
	}
	/** Pasted outside the box, and meant for it. */
	export function paste(e: ClipboardEvent) {
		box?.focus();
		onpaste(e);
		if (e.defaultPrevented) return;
		e.preventDefault();
		insert(e.clipboardData?.getData("text/plain") ?? "");
	}

	/** A message sent before, as it was: its files are chips again. */
	function recall(message: string) {
		const back = cutFiles(message);
		linked = back.files;
		void put(back.text);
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
		} else if (e.key === "ArrowUp" && (recalled >= 0 || empty)) {
			if (recalled < 0) history = [...new Set([...history, ...(past?.() ?? [])])].filter(Boolean);
			if (recalled + 1 >= history.length) return;
			e.preventDefault();
			recall(history[++recalled]!);
		} else if (e.key === "ArrowDown" && recalled >= 0) {
			e.preventDefault();
			recall(--recalled < 0 ? "" : history[recalled]!);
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
	{#if blocked?.title}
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
		{@render place?.()}
		{#if images.length || linked.length}
			<div class="images">
				{#each images as image (image.id)}
					<span class="thumb">
						<button
							type="button"
							class="see"
							aria-label={m.chat_file_preview({ name: image.name })}
							title={image.name}
							onclick={() => (seeing = image)}><img src={image.url || undefined} alt={image.name} /></button
						>
						<button
							type="button"
							class="off"
							aria-label={m.chat_remove_image()}
							title={m.chat_remove_image()}
							onclick={() => (images = images.filter((x) => x.id !== image.id))}><X size={11} /></button
						>
					</span>
				{/each}
				{#each chips(linked) as file (file.path)}
					<FileChip
						{...file}
						onopen={onfile}
						onremove={() => (linked = linked.filter((path) => path !== file.path))}
					/>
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
					asked = undefined;
					writing = true;
					look();
					oninput?.(box!.value);
				}}
				{onpaste}></textarea>
		</div>
		<div class="bar">
			{#if takesPictures || !nolinks}
				<button
					type="button"
					class="round"
					aria-label={nolinks ? m.chat_attach() : m.chat_file_attach()}
					title={nolinks ? m.chat_attach() : m.chat_file_attach()}
					onclick={() => void choose()}><Paperclip size={15} /></button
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
				{#if steers && ready}
					<!-- The other choice of the key, where it can be seen and pressed. -->
					<button
						type="button"
						class="later"
						title={m.chat_steer_later_about({ key: kbd("cmd-enter") })}
						onclick={() => void send(true)}>{m.chat_steer_later()}</button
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
{#if seeing}
	<Dialog
		bind:open={() => true, (open) => !open && ((seeing = undefined), box?.focus())}
		title={seeing.name}
		size="lg"
	>
		<img class="large" src={seeing.url} alt={seeing.name} />
	</Dialog>
{/if}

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
	.later {
		height: 28px;
		padding: 0 10px;
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 14px;
		background: none;
		font: inherit;
		font-size: 12px;
		white-space: nowrap;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.later:hover {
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
		align-items: flex-end;
		gap: 8px;
		max-height: 168px;
		overflow-y: auto;
		padding: 4px 6px 4px 4px;
	}
	.large {
		display: block;
		max-width: 100%;
		max-height: 70vh;
		margin: 0 auto;
		object-fit: contain;
	}
	.thumb .see {
		display: block;
		padding: 0;
		border: 0;
		border-radius: 10px;
		background: none;
		cursor: zoom-in;
	}
	.thumb {
		position: relative;
	}
	.thumb img {
		display: block;
		width: 64px;
		height: 64px;
		object-fit: cover;
		border-radius: 10px;
		box-shadow: 0 0 0 0.5px var(--ca-outline-subtle);
	}
	.thumb .off {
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
