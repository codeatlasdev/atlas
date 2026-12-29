<!--
	The first start of an agent: the same session drawn twice, as chat and as terminal. Chat first, one line each, and the
	key that moves between the two.
-->
<script lang="ts">
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const key = $derived(shortcutFor("atlas::ToggleChatTerminal"));
</script>

<div class="ways">
	<figure>
		<svg viewBox="0 0 160 100" aria-hidden="true">
			<rect class="paper" width="160" height="100" rx="8" />
			<rect class="mine" x="70" y="10" width="80" height="16" rx="8" />
			<rect class="ink" x="10" y="36" width="96" height="4" rx="2" />
			<rect class="ink" x="10" y="45" width="70" height="4" rx="2" />
			<rect class="card" x="10" y="56" width="140" height="34" rx="6" />
			<rect class="ink" x="18" y="64" width="44" height="4" rx="2" />
			<rect class="added" x="110" y="64" width="22" height="4" rx="2" />
			<rect class="removed" x="134" y="64" width="8" height="4" rx="2" />
			<rect class="added" x="18" y="74" width="90" height="4" rx="2" />
			<rect class="removed" x="18" y="81" width="62" height="4" rx="2" />
		</svg>
		<figcaption>
			<b>{m.project_chat_first_chat()}</b>
			<span>{m.project_chat_first_chat_about()}</span>
		</figcaption>
	</figure>
	<figure>
		<svg viewBox="0 0 160 100" aria-hidden="true">
			<rect class="screen" width="160" height="100" rx="8" />
			<path class="prompt" d="M10 12l5 4-5 4" />
			<rect class="bright" x="22" y="14" width="80" height="4" rx="2" />
			<rect class="dim" x="10" y="30" width="110" height="4" rx="2" />
			<rect class="dim" x="10" y="39" width="72" height="4" rx="2" />
			<rect class="dim" x="10" y="52" width="52" height="4" rx="2" />
			<rect class="added" x="18" y="61" width="90" height="4" rx="2" />
			<rect class="removed" x="18" y="70" width="62" height="4" rx="2" />
			<path class="prompt" d="M10 82l5 4-5 4" />
			<rect class="bright" x="22" y="83" width="6" height="8" />
		</svg>
		<figcaption>
			<b>{m.project_chat_first_terminal()}</b>
			<span>{m.project_chat_first_terminal_about()}</span>
		</figcaption>
	</figure>
</div>
{#if key}<p>{m.project_chat_first_switch({ key })}</p>{/if}

<style>
	.ways {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
		gap: 14px;
	}
	figure {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
		margin: 0;
	}
	svg {
		width: 100%;
		height: auto;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 8px;
	}
	figcaption {
		display: flex;
		flex-direction: column;
		font-size: 13px;
		color: var(--ca-text-primary);
	}
	figcaption span,
	p {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	p {
		margin: 10px 0 0;
	}
	.paper {
		fill: var(--ca-surface-base);
	}
	.screen {
		fill: var(--ca-surface-sunken);
	}
	.mine {
		fill: color-mix(in oklab, var(--ca-brand-main) 45%, var(--ca-surface-base));
	}
	.card {
		fill: var(--ca-surface-raised);
		stroke: var(--ca-outline-subtle);
	}
	.ink,
	.dim {
		fill: var(--ca-text-secondary);
		opacity: 0.5;
	}
	.bright {
		fill: var(--ca-text-primary);
		opacity: 0.8;
	}
	.prompt {
		fill: none;
		stroke: var(--ca-text-primary);
		stroke-width: 2;
	}
	.added {
		fill: var(--ca-semantic-success);
	}
	.removed {
		fill: var(--ca-semantic-error);
	}
</style>
