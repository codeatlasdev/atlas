<!-- The corner's cards as the app draws them: `?c=removed|deck|error|warning|saved|omp|long|stack` (stack is what the states read). -->
<script lang="ts">
	import { Button, toast } from "@codeatlasdev/ui";
	import { untrack } from "svelte";
	import CornerNotice from "#lib/shell/CornerNotice.svelte";
	import { marked, undoAction } from "#lib/shell/notice.svelte.ts";

	const q = new URLSearchParams(location.search);
	let { show }: { show?: string } = $props();
	const c = untrack(() => show) ?? q.get("c") ?? "stack";
	const pt = q.get("l") === "pt" || q.get("state") === "pt-BR";
	const name = c === "long" ? "Revisor de documentação e de testes" : "Revisor";

	toast.setMax(3);
	if (c === "removed" || c === "stack" || c === "long")
		marked({ crewmate: { id: "revisor", name } }).info(pt ? `${name} removido` : `Removed ${name}`, {
			duration: 60_000,
			action: undoAction(pt ? "Desfazer" : "Undo", pt ? `${name} voltou` : `${name} is back`, () => {}),
		});
	if (c === "deck") {
		marked("saved").success(pt ? "Ajustes salvos" : "Settings saved", { duration: 60_000 });
		marked("saved").info(pt ? "Tema trocado" : "Theme changed", { duration: 60_000 });
		marked("removed").info(pt ? "Terminal fechado" : "Terminal closed", {
			duration: 60_000,
			action: undoAction(pt ? "Desfazer" : "Undo", pt ? "Terminal de volta" : "Terminal is back", () => {}),
		});
	}
	if (c === "saved" || c === "stack")
		marked("saved").success(pt ? "Ajustes salvos" : "Settings saved", { duration: 60_000 });
</script>

{#if c === "error" || c === "stack"}
	{#snippet details()}<Button size="sm" variant="glass">{pt ? "Detalhes" : "Details"}</Button>{/snippet}
	<CornerNotice
		id="error"
		kind="alert"
		tone="error"
		title={pt ? "Não foi possível iniciar web" : "Could not start web"}
		body={pt ? "A porta 5173 já está em uso." : "Port 5173 is already in use."}
		actions={details}
		ondismiss={() => {}}
	/>
{:else if c === "warning"}
	{#snippet report()}
		<Button size="sm" variant="ghost">{pt ? "Dispensar" : "Dismiss"}</Button>
		<Button size="sm">{pt ? "Relatar" : "Report"}</Button>
	{/snippet}
	<CornerNotice
		id="warning"
		kind="alert"
		tone="warning"
		title={pt ? "O Atlas fechou sozinho" : "Atlas closed by itself"}
		body={pt ? "A última sessão terminou sem aviso." : "The last session ended without warning."}
		actions={report}
		pair
		ondismiss={() => {}}
	/>
{:else if c === "omp"}
	{#snippet act()}
		<Button size="sm" variant="ghost">{pt ? "Agora não" : "Not now"}</Button>
		<Button size="sm">{pt ? "Ativar" : "Enable"}</Button>
	{/snippet}
	<CornerNotice
		id="omp"
		kind="suggestion"
		tone="info"
		mark={{ agent: "omp" }}
		title={pt ? "Ativar a integração do omp" : "Enable omp integration"}
		body={pt
			? "O Atlas mostra o que o omp está fazendo em cada worktree."
			: "Atlas can show what omp is doing in each worktree."}
		actions={act}
		pair
		ondismiss={() => {}}
	/>
{/if}
