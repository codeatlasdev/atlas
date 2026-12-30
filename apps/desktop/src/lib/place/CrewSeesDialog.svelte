<!-- One switch per crew server: whether its crewmates see the person's agents of this project, and why not. -->
<script lang="ts">
	import { Dialog, Switch, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crewSees, type SeesServer } from "#lib/place/crewSees.svelte.ts";

	let { dir, onclose }: { dir: string; onclose: () => void } = $props();

	/** `off` is the switch itself; every other reason is one the switch cannot change. */
	function reason(s: SeesServer): string {
		const server = crewServerLabel(s.name);
		switch (s.why) {
			case "members":
				return m.place_sees_why_members({ server });
			case "no_link":
				return m.place_sees_why_no_link({ server });
			case "older":
				return m.place_sees_why_older({ server });
			case "no_crewmate":
				return m.place_sees_why_no_crewmate({ server });
			case "unreachable":
				return m.place_sees_why_unreachable({ server });
			default:
				return "";
		}
	}
</script>

<Dialog
	open
	title={m.place_sees_title()}
	description={m.place_sees_what()}
	onOpenChange={(o) => !o && onclose()}
>
	{#each crewSees.of(dir) as s (s.server)}
		{@const why = reason(s)}
		<div class="server">
			<Switch
				label={m.place_sees_switch({ server: crewServerLabel(s.name) })}
				checked={s.on && !why}
				disabled={!!why}
				onchange={(on) => void crewSees.set(dir, s.server, on).catch((e) => toast.error(errText(e)))}
			/>
			{#if why}<p>{why}</p>{/if}
		</div>
	{/each}
</Dialog>

<style>
	.server {
		padding: 8px 0;
		overflow-wrap: anywhere;
	}
	p {
		margin: 4px 0 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
</style>
