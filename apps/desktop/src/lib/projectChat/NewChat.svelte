<!--
	A worktree with nothing open: the first screen of a chat, before there is one. Nothing is created until the person
	sends; what is written is kept per project. The chat starts where the line in the box says.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { proposeName } from "#lib/branchName.ts";
	import Composer from "#lib/chat/Composer.svelte";
	import ModePill from "#lib/chat/ModePill.svelte";
	import StartTitle from "#lib/chat/StartTitle.svelte";
	import StartMore from "#lib/chat/StartMore.svelte";
	import { loadDraft, saveDraft, type Attachment } from "#lib/chat/draft.ts";
	import { takesKeys } from "#lib/chat/takesKeys.ts";
	import { cutFiles } from "#lib/chat/files.ts";
	import { startOf, type Selection } from "#lib/chat/picker.ts";
	import { startIn } from "#lib/computers/startIn.ts";
	import { useRunOn } from "#lib/computers/useRunOn.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { shell } from "#lib/shell/shell.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { worktreeFiles } from "#lib/stores/files.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { worktrees } from "#lib/stores/worktrees.svelte.ts";
	import { enginesAt, folderOf, liveChat, loadEngines } from "./chats.svelte.ts";
	import Moving from "./Moving.svelte";
	import PlaceChips from "./PlaceChips.svelte";
	import RecentSessions from "./RecentSessions.svelte";
	import SessionPicker from "./SessionPicker.svelte";
	import { listSessions, usable, type Session } from "./sessions.ts";
	import { draftOf, keepWhere, whereOf } from "./where.ts";

	let {
		worktreeId,
		agent: first,
		focused = false,
	}: { worktreeId: string; agent: string; focused?: boolean } = $props();

	let box = $state<Composer>();
	// Again each time a new chat is asked for with this screen already here.
	$effect(() => (void ws.asked, focused && box ? takesKeys(box) : undefined));

	const key = $derived(draftOf(worktreeId));
	const here = $derived(ws.worktree(worktreeId));
	const repo = $derived(here?.repoId ?? worktreeId);
	const run = useRunOn(() => worktreeId);

	let picked = $state<Selection>();
	/** The folder the engines are asked about: a project's settings may name another model. */
	const cwd = $derived(folderOf(worktreeId));
	const known = $derived(enginesAt(cwd));
	$effect(() => void loadEngines(false, cwd));
	const opens = $derived(known.find((e) => e.id === (picked?.engine ?? first)));
	/** What runs when nothing is chosen: on screen before the first message, and never asked for. */
	const usual = $derived(opens && startOf(opens));
	const selection = $derived<Selection>(picked ?? usual ?? { engine: first, model: "" });
	const label = $derived(agents.list.find((a) => a.id === selection.engine)?.label ?? selection.engine);

	/** What it may do without asking is seen before the first message, and chosen per engine. */
	const offered = $derived(opens?.modes ?? []);
	let modePicked = $state.raw<Record<string, string>>({});
	const mode = $derived(modePicked[selection.engine] ?? opens?.mode);

	let written = $state(untrack(() => loadDraft(key).text));
	let branch = $state<string>();
	const name = $derived(branch ?? proposeName(cutFiles(written).text));
	const offersWhere = $derived(store.projects.some((p) => p.id === repo && p.kind !== "folder"));
	let chosen = $state.raw<ReturnType<typeof whereOf>>();
	const where = $derived(offersWhere ? (chosen ?? whereOf(repo)) : undefined);

	let picking = $state(false);
	let files = $state<string[]>([]);
	let past = $state.raw<Session[]>([]);
	$effect(() => {
		const [id, path] = [worktreeId, here?.path];
		let live = true;
		past = [];
		void worktreeFiles(id).then((f) => live && (files = f));
		if (path)
			void listSessions({ cwds: [path], limit: 10 }).then(
				(r) => live && (past = r.sessions.filter(usable).slice(0, 4)),
				() => {},
			);
		return () => (live = false);
	});

	/** The worktree being created for what was sent. */
	let moving = $state.raw<{ name: string; held: string[] }>();

	/** Every failure here was said where it happened; the throw gives the words back to the box. */
	async function send(text: string, images: Attachment[]) {
		const { engine } = selection;
		// Only what differs from the engine's own settings is said: the rest stays theirs, also when they change.
		const model = selection.model !== usual?.model ? selection.model : undefined;
		const effort = selection.effort !== usual?.effort ? selection.effort : undefined;
		const wanted = name || "chat";
		const there = await startIn(worktreeId);
		if (!there) throw new Error("not started");
		let into: string | undefined = there;
		if (where === "new") {
			moving = { name: wanted, held: [text] };
			into = await worktrees.create(
				{ repoId: ws.worktree(there)?.repoId ?? there, name: wanted },
				{ terminal: false },
			);
			moving = undefined;
		}
		const tab = into && (await agents.launch(into, engine, { chat: true }));
		if (!tab || !tab.conversation) throw new Error("not started");
		const { conversation } = liveChat(tab.conversation);
		await conversation.open();
		if (model || effort)
			await conversation.setOptions({ ...(model ? { model } : {}), ...(effort ? { effort } : {}) });
		const asked = modePicked[engine];
		if (asked) {
			await conversation.setOptions({ mode: asked });
			// It refused and said why: a message never runs in another mode than the one on screen.
			if (conversation.options.mode !== asked) throw new Error("mode not set");
		}
		await conversation.send(
			text,
			images.filter((i) => i.url),
		);
	}

	/** What is written goes along to the other project. */
	function go(id: string) {
		const draft = loadDraft(key);
		if (draft.text || draft.images.length) {
			saveDraft(draftOf(id), draft);
			saveDraft(key, { text: "", images: [] });
		}
		shell.select(id);
	}
</script>

<div class="new-chat" data-chat>
	<div class="top"><SessionPicker from={{ worktreeId }} self="" bind:open={picking} /></div>
	<StartTitle />
	<div class="box">
		<Composer
			bind:this={box}
			draftKey={key}
			{files}
			engine={label}
			onsend={send}
			blocked={moving ? { title: "", held: true } : undefined}
			ondraft={(d) => (written = d.text)}
			place={chips}
			pills={offered.length ? modes : undefined}
			above={moving ? creating : undefined}
			models={known.length
				? {
						engines: known,
						starting: true,
						selection,
						onselect: (next) => (picked = next),
						onrefresh: () => void loadEngines(true, cwd),
					}
				: undefined}
		/>
	</div>
	<StartMore recent={past.length ? recent : undefined} />
</div>

{#snippet modes()}
	<ModePill
		{mode}
		engine={label}
		modes={offered}
		isDefault={!modePicked[selection.engine]}
		onchange={(next) => (modePicked = { ...modePicked, [selection.engine]: next })}
	/>
{/snippet}
{#snippet creating()}<Moving {...moving!} />{/snippet}
{#snippet recent()}
	<RecentSessions sessions={past} from={{ worktreeId }} onall={() => (picking = true)} />
{/snippet}
{#snippet chips()}
	<PlaceChips
		{worktreeId}
		{where}
		{name}
		onwhere={(next) => {
			chosen = next;
			keepWhere(repo, next);
		}}
		onname={(next) => (branch = next)}
		onproject={go}
		more={run.r ? computer : undefined}
	/>
{/snippet}
{#snippet computer()}
	<Lazy load={() => import("#lib/computers/RunOn.svelte")} props={{ r: run.r!, projectId: worktreeId }} />
{/snippet}

<style>
	.new-chat {
		position: relative;
		display: flex;
		flex: 1;
		flex-direction: column;
		min-width: 0;
		min-height: 0;
	}
	.top {
		display: flex;
		justify-content: flex-end;
		padding: 4px 12px;
	}
	.box {
		width: 100%;
		max-width: 776px;
		box-sizing: border-box;
		margin: 0 auto;
		padding: 6px 20px 10px;
	}
</style>
