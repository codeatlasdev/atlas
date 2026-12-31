<!-- The last sessions of this folder, or of the project when the folder has none, on a chat nothing was said in yet. -->
<script lang="ts">
	import { m } from "#lib/i18n/m.ts";
	import SessionRow from "./SessionRow.svelte";
	import { goSession, keyOf, type From, type Session } from "./sessions.ts";

	let { sessions, from, onall }: { sessions: Session[]; from: From; onall: () => void } = $props();
</script>

<section aria-labelledby="recent-sessions">
	<h3 id="recent-sessions">{m.project_chat_sessions_continue()}</h3>
	<ul>
		{#each sessions as s (keyOf(s))}
			<li>
				<button
					type="button"
					title={s.prompt ?? s.title ?? undefined}
					onclick={(e) => void goSession(s, e.metaKey || e.ctrlKey ? { ...from, instead: undefined } : from)}
				>
					<SessionRow {s} />
				</button>
			</li>
		{/each}
	</ul>
	<button type="button" class="all" onclick={onall}>{m.project_chat_sessions_all()}</button>
</section>

<style>
	section {
		display: flex;
		flex-direction: column;
		gap: 4px;
		width: 100%;
		max-width: 560px;
	}
	h3 {
		margin: 0;
		padding: 0 14px;
		font-size: 12px;
		font-weight: 600;
		text-align: left;
		color: var(--ca-text-secondary);
	}
	ul {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	button {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		min-width: 0;
		padding: 7px 14px;
		border: 0;
		border-radius: 10px;
		background: none;
		font: inherit;
		cursor: default;
	}
	button:hover {
		background: var(--ca-vibrancy-fill);
	}
	.all {
		justify-content: center;
		font-size: 12px;
		font-weight: 600;
		color: var(--ca-text-secondary);
	}
</style>
