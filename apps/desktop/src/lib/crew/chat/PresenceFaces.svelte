<script lang="ts">
	/**
	 * PresenceFaces — who else has this crewmate's chat open, in its header (#1316): their faces, and a line when one of them
	 * is typing. hostd says it (`crew_presence`), never the other client; it goes away with the person.
	 */
	import { AvatarGroup } from "@codeatlasdev/ui";
	import type { People } from "#lib/crew/people/people.ts";
	import { authorNamed } from "./authors.ts";
	import { hereLine, others, typingLine, type Here } from "./presence.ts";

	interface Props {
		here: Here[];
		people: People | null;
	}

	let { here, people }: Props = $props();

	const me = $derived(people?.me ?? "");
	const nameOf = (h: Here) => authorNamed({ kind: "member", id: h.id, name: h.name }, people);
	const others_ = $derived(others(here, me));
	const label = $derived(hereLine(here, me, nameOf));
	const typing = $derived(typingLine(here, me, nameOf));
</script>

{#if others_.length}
	<div class="here" role="status">
		<AvatarGroup
			size="xs"
			max={3}
			label={label}
			items={others_.map((p) => ({ name: nameOf(p) }))}
			style="--ca-avatar-group-overlap: 0px; --ca-avatar-group-ring: transparent; gap: 2px"
		/>
		<span class="line" class:typing={typing !== ""}>{typing || label}</span>
	</div>
{/if}

<style>
	.here {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.line {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.typing {
		color: var(--ca-text-primary);
	}
</style>
