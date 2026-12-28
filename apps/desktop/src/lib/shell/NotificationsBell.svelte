<script lang="ts">
	/** The notifications bell every main-column header carries, at the start of its actions. */
	import InboxBell from "#lib/shell/InboxBell.svelte";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	function open(id: string) {
		const n = agents.inbox.find((x) => x.id === id);
		if (!n) return;
		n.read = true;
		ws.appMode = "ide";
		ws.view = "worktree";
		store.selected = n.worktreeId;
		ws.select(n.worktreeId);
		if (ws.tab(n.tabId)) ws.activate(n.tabId);
	}
</script>

<InboxBell
	items={agents.inbox.map((n) => ({
		id: n.id,
		title: n.title,
		body: agents.inboxBody(n),
		read: n.read,
		time: new Date(n.ts).toLocaleTimeString(),
		variant: n.state === "needs_you" ? "warning" : "success",
	}))}
	onRead={open}
	onReadAll={() => agents.inbox.forEach((n) => (n.read = true))}
	onClear={() => (agents.inbox = [])}
	onSettings={() => updates.show("notifications")}
/>
