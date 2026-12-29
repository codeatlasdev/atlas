<!-- A tab closed with its agent at rest (#1573): it leaves and the corner offers Undo. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { closeAsking } from "#lib/shell/closeGuard.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";

	ws.doc.worktrees = [{ id: "w", repoId: "w", path: "/w", name: "shop", isMain: true } as never];
	ws.select("w");
	const tab = ws.openTab("w", { kind: "terminal", label: "omp", pty: "p1", agent: "omp" });
	onMount(() => void closeAsking([tab.id]));
</script>

<p>shop</p>
