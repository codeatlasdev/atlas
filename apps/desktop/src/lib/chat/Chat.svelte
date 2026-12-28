<!--
	A conversation: the thread, what runs and the message box. The crew chat and the project chat are this with their own
	header above, composer options and card actions.
-->
<script lang="ts">
	import { untrack, type ComponentProps, type Snippet } from "svelte";
	import { toast } from "@codeatlasdev/ui";
	import { api } from "#lib/api.ts";
	import { b64encode } from "#lib/b64.ts";
	import { m } from "#lib/i18n/m.ts";
	import { makeRoomForCorner } from "#lib/shell/cornerClear.ts";
	import type { Attachment } from "./draft.ts";
	import { provideFiles } from "./paths.ts";
	import { conversationPictures } from "./pictures.ts";
	import { providePictures, type PictureSource } from "./pictureSource.ts";
	import PictureViewer from "./PictureViewer.svelte";
	import type { PictureRef } from "./wire.ts";
	import ChatTools from "./ChatTools.svelte";
	import Composer from "./Composer.svelte";
	import { prefs } from "./prefs.svelte.ts";
	import type { ChildItem } from "./model.ts";
	import Start from "./Start.svelte";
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
		files,
	}: Pick<
		ComponentProps<typeof Thread>,
		"turns" | "options" | "actions" | "snippets" | "answeredBy" | "place"
	> & {
		composer: ComponentProps<typeof Composer>;
		/** The crew place: its face fills a conversation with no messages yet. */
		crewmate?: ComponentProps<typeof Start>["crewmate"];
		/** The project place, for a conversation with no messages yet. */
		project?: ComponentProps<typeof Start>["project"];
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
		/** How a path of `composer.files` opens, and the folder they are in. Absent: paths stay text. */
		files?: { root: string | undefined; open: (path: string, line?: number) => void } | undefined;
	} = $props();

	untrack(() => files) &&
		provideFiles({
			list: () => composer.files ?? [],
			root: () => files?.root,
			open: (path, line) => files?.open(path, line),
		});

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
			allow: answering(actions.allow),
			always: answering(actions.always),
			deny: answering(actions.deny),
			pick: answering(actions.pick),
			pickMany: answering(actions.pickMany),
			trust: answering(actions.trust),
		},
	);

	const reading = $derived({ ...options, keepOpen: prefs.keepOpen });
	const latest = $derived(turns.at(-1));
	const view = $derived(latest ? viewTurn(latest.turn, latest.input, reading) : undefined);
</script>

<!-- Takes focus on a click on nothing in particular, so the keys pressed after are this conversation's. -->
<div
	bind:this={root}
	class="chat"
	data-corner-room
	use:makeRoomForCorner
	style:--chat-accent={accent}
	data-chat
	tabindex="-1"
>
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
			<Start {crewmate} {project} {starters} offline={options.offline} />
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
			/>
		{/if}
		<div class="dock">
			{#if view}
				<Strips running={view.running} plan={view.plan} onstop={onstopchild} onopen={actions?.openChild} />
			{/if}
			<!-- Nothing runs behind a folder not trusted, so there is nothing to stop or queue after. -->
			<Composer
				bind:this={box}
				{...composer}
				onsend={send}
				working={composer.working && !latest?.input.trust}
			/>
		</div>
	</div>
	{#if viewing !== undefined && pictures[viewing]}
		<PictureViewer
			all={pictures}
			index={viewing}
			onindex={(i) => (viewing = i)}
			onclose={() => (viewing = undefined)}
			onuse={composer.blocked?.readOnly || composer.pictures === false ? undefined : use}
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
		/* The corner's cards stand in a band of their own over the conversation, away from what is written and pressed. */
		padding-top: var(--corner-room, 0px);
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
		gap: 6px;
		width: 100%;
		max-width: 776px;
		margin: 0 auto;
		padding: 6px 20px 10px;
		box-sizing: border-box;
	}
</style>
