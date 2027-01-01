<script lang="ts">
	// The agent dock is its own webview: no app shell, no workspace, no menu sync.
	import "@codeatlasdev/ui/styles/global.css";
	import "@codeatlasdev/ui/styles/materials.css";
	import "../../app.css";
	import { Toaster } from "@codeatlasdev/ui";
	import { onMount, type Snippet } from "svelte";
	import Contain from "#lib/errors/Contain.svelte";
	import { startErrorHandler } from "#lib/errors/errors.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { children }: { children: Snippet } = $props();

	onMount(() => startErrorHandler("dock"));
</script>

<Contain where="Agent dock" title={m.tray_dock_layout_error_title()} hint={m.tray_layout_error_hint()}>
	{@render children()}
</Contain>
<Toaster />
