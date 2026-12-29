<!-- The project a notice is about (its tile), else what happened as a small drawing: loaded after startup. Colours are theme tokens; shapes differ, not only colour. -->
<script lang="ts">
	import ProjectIcon from "./ProjectIcon.svelte";
	import type { Verb } from "./notice.svelte.ts";

	let { verb, project }: { verb?: Verb; project?: string } = $props();

	/** [the body that takes a wash, the lines over it] */
	const DRAWN: Record<Verb, [string, string]> = {
		removed: ["M8 10h12l-1.2 13.5H9.2z", "M6 8h16M11.5 8V5.5h5V8M12 14v6m4-6v6"],
		saved: ["M7 4h11l4 4v16H7z", "M11 16l3 3 5-6"],
		copied: ["M10 9h13v15H10z", "M18 9V4H5v15h5"],
		sent: ["M4 13 24 4l-6 20-5-7z", "M13 17 24 4"],
		added: ["M5 8h18v16H5z", "M14 11v10m-5-5h10"],
	};
</script>

{#if project}
	<ProjectIcon id={project} size={24} />
{:else if verb}
	<svg viewBox="0 0 28 28" width="28" height="28" data-verb={verb} aria-hidden="true">
		<path class="wash" d={DRAWN[verb][0]} />
		<path d={DRAWN[verb][0]} />
		<path d={DRAWN[verb][1]} />
	</svg>
{/if}

<style>
	svg {
		display: block;
		fill: none;
		stroke: currentColor;
		stroke-width: 1.6;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.wash {
		fill: currentColor;
		opacity: 0.14;
		stroke: none;
	}
</style>
