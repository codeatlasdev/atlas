<!--
	A conversation: the thread, what runs and the message box. The crew chat and the project chat are this with their own
	header above, composer options and card actions.
-->
<script lang="ts">
	import { SvelteSet } from "svelte/reactivity";
	import { Paperclip } from "@lucide/svelte";
	import { tick, untrack, type ComponentProps, type Snippet } from "svelte";
	import { toast } from "@codeatlasdev/ui";
	import { api } from "#lib/api.ts";
	import { b64encode } from "#lib/b64.ts";
	import { m } from "#lib/i18n/m.ts";
	import { makeRoomForCorner } from "#lib/shell/cornerClear.ts";
	import { takesFiles } from "#lib/shell/fileDrop.ts";
	import { PATH_TYPE } from "#lib/shell/pathDrag.ts";
	import type { Attachment } from "./draft.ts";
	import { provideFiles } from "./paths.ts";
	import { conversationPictures } from "./pictures.ts";
	import { providePictures, type PictureSource } from "./pictureSource.ts";
	import PictureViewer from "./PictureViewer.svelte";
	import type { PictureRef } from "./wire.ts";
	import Assets from "./Assets.svelte";
	import ChatTools from "./ChatTools.svelte";
	import Composer from "./Composer.svelte";
	import Dock, { type Decisions } from "./Dock.svelte";
	import { isLoose, pastOf, writes } from "./composer.ts";
	import { prefs } from "./prefs.svelte.ts";
	import type { ChildItem } from "./model.ts";
	import Start from "./Start.svelte";
	import StartMore from "./StartMore.svelte";
	import StartTitle from "./StartTitle.svelte";
	import Strips from "./Strips.svelte";
	import Thread from "./Thread.svelte";
	import { viewTurn } from "./view.ts";

	let {
		turns,
		options = {},
		composer,
		crewmate,
		project,
		starters,
		actions,
		snippets,
		answeredBy,
		onstopchild,
		place,
		accent,
		transcript = $bindable(),
		loadPicture = () => Promise.reject(new Error("no picture source")),
		readPicture = () => Promise.reject(new Error("no picture source")),
		savePicture = saveToFile,
		box = $bindable(),
		empty,
		decisions,
		files,
		beside,
	}: Pick<
		ComponentProps<typeof Thread>,
		"turns" | "options" | "actions" | "snippets" | "answeredBy" | "place"
	> & {
		composer: ComponentProps<typeof Composer>;
		/** The crew place: its face fills a conversation with no messages yet. */
		crewmate?: ComponentProps<typeof Start>["crewmate"];
		/** The project place, for a conversation with no messages yet. */
		project?: ComponentProps<typeof StartMore> | undefined;
		/** True things to start from, given by the place. */
		starters?: ComponentProps<typeof Start>["starters"];
		onstopchild?: ((child: ChildItem) => void) | undefined;
		/** The place's colour. */
		accent?: string | undefined;
		transcript?: ComponentProps<typeof Thread>["transcript"];
		/** How the place reads a picture's bytes. */
		loadPicture?: PictureSource["load"] | undefined;
		readPicture?: PictureSource["read"] | undefined;
		/** Writes one to a file the person picks. */
		savePicture?: ((picture: PictureRef) => unknown) | undefined;
		/** The message box, for a place that writes into it. */
		box?: ReturnType<typeof Composer> | undefined;
		/** Shown instead of the start when there are no turns (first tasks, loading, a load error). */
		empty?: Snippet | undefined;
		/** What waits for the person, drawn above the box instead of in the thread. */
		decisions?: Decisions | undefined;
		/**
		 * How a path of `composer.files` opens, and the folder they are in. Absent: paths stay text. `openAny` opens a
		 * whole path; `reads`: whether this app can look at it (it is not another computer's).
		 */
		files?:
			| {
					root: string | undefined;
					open: (path: string, line?: number) => void;
					openAny?: ((path: string) => void) | undefined;
					reads?: ((path: string) => boolean) | undefined;
			  }
			| undefined;
		/** What the place opens under the thread, that is of no turn. */
		beside?: Snippet | undefined;
	} = $props();

	let dock = $state<ReturnType<typeof Dock>>();
	const docked = $derived(
		!!decisions?.asks.length &&
			!options.offline &&
			(decisions.whenReadOnly === true || !composer.blocked?.readOnly),
	);
	untrack(() => files) &&
		provideFiles({
			list: () => composer.files ?? [],
			root: () => files?.root,
			open: (path, line) => files?.open(path, line),
			openAny: (path) => files?.openAny?.(path),
			reads: (path) => files?.reads?.(path) ?? false,
		});

	/** Files are held over the conversation: anywhere on it is the message box. */
	let over = $state(false);
	const takes = () => !composer.blocked?.readOnly && viewing === undefined;
	const taker = takesFiles({
		takes,
		over: (on) => (over = on),
		drop: (paths) => void box?.link(paths).then(() => box?.focus()),
	});
	/** A file of the app's own explorer, which is a drag of the page. */
	const ofPage = (e: DragEvent) => takes() && !!e.dataTransfer?.types.includes(PATH_TYPE);
	function ondragover(e: DragEvent) {
		if (!ofPage(e)) return;
		e.preventDefault();
		over = true;
	}
	function ondragleave(e: DragEvent) {
		if (!root?.contains(e.relatedTarget as Node | null)) over = false;
	}
	function ondrop(e: DragEvent) {
		if (!ofPage(e)) return;
		e.preventDefault();
		e.stopPropagation();
		over = false;
		void box?.link([e.dataTransfer!.getData(PATH_TYPE)], true).then(() => box?.focus());
	}

	/** Typed or pasted with the focus on the conversation: it is for the box, which takes the key that is under way. */
	const forBox = (e: Event) => takes() && isLoose(e.target);

	/** The picture open in the viewer. */
	let viewing = $state<number>();
	const pictures = $derived(viewing === undefined ? [] : conversationPictures(turns));
	providePictures({
		load: (picture, size) => loadPicture(picture, size),
		read: (picture) => readPicture(picture),
		open: (picture: PictureRef) => {
			const at = conversationPictures(turns).findIndex((s) => s.picture.hash === picture.hash);
			if (at >= 0) viewing = at;
		},
	});

	async function use(picture: PictureRef) {
		const bytes = await readPicture(picture);
		await box?.attach([new File([bytes], picture.name ?? "picture", { type: picture.mime })]);
	}

	/** A marked part of a picture, and the person's words about it, into the message box. */
	async function mark(file: File, words: string) {
		// Behind the open viewer the box takes no focus.
		viewing = undefined;
		await tick();
		await box?.attach([file]);
		if (words) box?.prepend(words);
		else box?.focus();
	}

	/** The plan in the thread is in sight: the strip above the box does not say it again. */
	let planSeen = $state(false);
	/** A job whose row is in sight is not said again; a helper stays, which is stopped from here. */
	const rowsSeen = new SvelteSet<string>();

	/** The picture written where the person says. */
	async function saveToFile(picture: PictureRef) {
		const bytes = await (await readPicture(picture)).arrayBuffer();
		const kind = picture.mime.split("/")[1]?.split("+")[0] || "png";
		const path = await api.saveFile(
			{ defaultPath: picture.name ?? `picture.${kind}` },
			b64encode(new Uint8Array(bytes)),
		);
		if (path) toast.success(m.chat_picture_saved({ file: path.split(/[\\/]/).pop()! }));
	}

	/** The number of an option, written and sent, answers that option; a question that takes several takes "1 3". */
	function send(text: string, images: Attachment[]) {
		// Whoever sends wants to see it, also from the start of a long answer where the thread had stayed.
		transcript?.jump();
		if (docked) {
			// A draft begun before the card is a message, whatever it looks like.
			return dock?.send(text, images) ?? composer.onsend(text, images);
		}
		const asked = view?.blocks.findLast((b) => b.kind === "question" && b.open && !b.ask.answer);
		if (!composer.answering || images.length || asked?.kind !== "question")
			return composer.onsend(text, images);
		const written = text.split(/[\s,]+/).filter(Boolean);
		const keys = [...new Set(written)].map((n) =>
			/^\d+$/.test(n) ? asked.ask.options[Number(n) - 1]?.key : undefined,
		);
		if (!keys.length || (keys.length > 1 && !asked.ask.multi) || keys.some((k) => k === undefined))
			return composer.onsend(text, images);
		return composer.onsend(keys.join(", "), images, keys as string[]);
	}

	/** Puts a message back in the box, ahead of what is written there: for "Edit" and "Not now". */
	export const write = (text: string, images?: Attachment[]) => box?.prepend(text, images);
	export const focus = () => box?.focus();

	let root = $state<HTMLDivElement>();
	/** An answered card is gone, and the focus that was on it: it goes where the person writes next. */
	function answering<A extends unknown[]>(act: ((...args: A) => void) | undefined) {
		return (
			act &&
			((...args: A) => {
				// A digit answers from wherever the focus is; only a press on the card itself has one to move.
				const onCard = document.activeElement?.closest("[data-card]");
				act(...args);
				if (onCard) box?.focus();
			})
		);
	}
	const cardActions = $derived(
		actions && {
			...actions,
			pick: answering(actions.pick),
			pickMany: answering(actions.pickMany),
			trust: answering(actions.trust),
		},
	);

	const reading = $derived({ ...options, keepOpen: prefs.keepOpen, docked });
	const latest = $derived(turns.at(-1));
	const view = $derived(latest ? viewTurn(latest.turn, latest.input, reading) : undefined);

	/** What is alive: the newest turn's, and the background jobs that earlier ones left running. */
	const background = $derived([
		...turns
			.slice(0, -1)
			.flatMap((t) =>
				(t.turn?.items ?? []).filter(
					(x): x is ChildItem =>
						x.kind === "child" &&
						x.childKind === "background" &&
						(x.state === "running" || x.state === "waiting"),
				),
			),
		...(view?.running ?? []),
	]);
</script>

<!-- Takes focus on a click on nothing in particular, so the keys pressed after are this conversation's. -->
<div
	bind:this={root}
	class="chat"
	data-ground
	data-corner-room
	use:makeRoomForCorner={turns.length > 0}
	style:--chat-accent={accent}
	data-chat
	tabindex="-1"
	role="presentation"
	{ondragover}
	{ondragleave}
	{ondrop}
	onkeydown={(e) => forBox(e) && writes(e) && box?.focus()}
	onpaste={(e) => forBox(e) && box?.paste(e)}
	{@attach taker}
>
	{#if over}
		<div class="drop" role="status">
			<Paperclip size={22} aria-hidden="true" />
			<b>{m.chat_file_drop()}</b>
			<span>{composer.nolinks ?? (composer.carries ? m.chat_file_carried() : m.chat_file_drop_hint())}</span>
		</div>
	{/if}
	{#if turns.length}
		<ChatTools
			{root}
			{turns}
			options={reading}
			{transcript}
			onquote={composer.blocked?.readOnly ? undefined : (words) => void box?.quote(words)}
		/>
	{/if}
	<!-- Behind the open viewer nothing takes focus or a press. -->
	<div class="behind" inert={viewing !== undefined}>
		{#if turns.length === 0 && empty}
			{@render empty()}
		{:else if turns.length === 0}
			{#if project}<StartTitle />{:else}<Start {crewmate} {starters} offline={options.offline} />{/if}
		{:else}
			<Thread
				bind:transcript
				{turns}
				options={reading}
				actions={{ ...cardActions, stop: cardActions?.stop ?? composer.onstop }}
				{snippets}
				{answeredBy}
				{place}
				announces={!crewmate}
				onplan={(seen) => (planSeen = seen)}
				onrows={(id, seen) => (seen ? rowsSeen.add(id) : rowsSeen.delete(id))}
			/>
		{/if}
		<div class="dock" data-corner-floor>
			{@render beside?.()}
			<div class="over">
				{#if view}
					<Strips
						running={background.filter((c) => c.childKind !== "background" || !rowsSeen.has(c.id))}
						plan={planSeen ? undefined : view.plan}
						onstop={onstopchild}
						onopen={actions?.openChild}
					/>
				{/if}
				<Assets {turns} folder={options.folder} />
			</div>
			{#if docked}<Dock bind:this={dock} decisions={decisions!} {turns} {box} />{/if}
			<!-- Nothing runs behind a folder not trusted, so there is nothing to stop or queue after. -->
			<Composer
				bind:this={box}
				{...composer}
				placeholder={composer.placeholder ?? (docked ? dock?.invites() : undefined)}
				past={() => pastOf(turns)}
				onfile={files?.openAny}
				onsend={send}
				onsendnow={composer.onsendnow &&
					((q) => {
						transcript?.jump();
						composer.onsendnow?.(q);
					})}
				onsteer={composer.onsteer &&
					((text, images) => {
						transcript?.jump();
						return composer.onsteer?.(text, images);
					})}
				ondraft={(d) => {
					dock?.draft(d);
					composer.ondraft?.(d);
				}}
				answering={composer.answering ||
					(docked && !decisions!.asks[0]!.locked && !decisions!.asks[0]!.options_only)}
				says={docked ? (text, pictures) => dock?.says(text, pictures) : undefined}
				working={composer.working && !latest?.input.trust}
			/>
		</div>
		<!-- After the box, which stays the same one when the first message leaves. -->
		{#if turns.length === 0 && project && !empty}<StartMore {...project} />{/if}
	</div>
	{#if viewing !== undefined && pictures[viewing]}
		<PictureViewer
			all={pictures}
			index={viewing}
			onindex={(i) => (viewing = i)}
			onclose={() => (viewing = undefined)}
			onuse={composer.blocked?.readOnly || composer.pictures === false ? undefined : use}
			onmark={composer.blocked?.readOnly || composer.pictures === false ? undefined : mark}
			folder={options.folder}
			onsave={savePicture}
		/>
	{/if}
</div>

<style>
	.chat {
		--chat-accent: var(--ca-brand-main);
		position: relative;
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
		min-height: 0;
		background: var(--ca-surface-base);
		outline: none;
	}
	/* Over everything and pressed through: what is under the pointer stays the conversation. */
	.drop {
		position: absolute;
		inset: 8px;
		z-index: 5;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 6px;
		padding: 20px;
		border: 1.5px dashed var(--chat-accent);
		border-radius: 14px;
		background: color-mix(in oklab, var(--chat-accent) 10%, var(--ca-surface-base) 82%);
		text-align: center;
		font-size: 13px;
		color: var(--ca-text-secondary);
		pointer-events: none;
	}
	.drop b {
		font-size: 15px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.drop :global(svg) {
		color: var(--chat-accent);
	}
	.over {
		display: flex;
		align-items: flex-end;
		gap: 8px;
	}
	.over:empty {
		display: none;
	}
	.behind {
		display: contents;
	}
	/* Under the viewer the thread keeps its place and paints nothing. */
	.behind[inert] {
		visibility: hidden;
	}
	.dock {
		display: flex;
		flex-direction: column;
		min-height: 0;
		gap: 6px;
		width: 100%;
		max-width: 776px;
		/* The corner's cards stand in a band of their own over the box, away from what is written and pressed. */
		margin: var(--corner-room, 0px) auto 0;
		padding: 6px 20px 10px;
		box-sizing: border-box;
	}
</style>
