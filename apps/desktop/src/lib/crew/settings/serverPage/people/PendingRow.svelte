<!-- One pending invite: the role it gives, when it expires, who made it, Copy link and Revoke. -->
<script lang="ts">
	import { Badge, Button } from "@codeatlasdev/ui";
	import { Link2 } from "@lucide/svelte";
	import { list, relative } from "#lib/i18n/fmt.ts";
	import type { PeopleStore } from "#lib/crew/people/people.svelte.ts";
	import { nameOf } from "#lib/crew/people/people.ts";
	import { type InviteRecord, projectNames } from "#lib/crew/invite/invite.ts";
	import { roleLabel } from "#lib/crew/people/roleText.ts";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		store,
		invite,
		now,
		oncopy,
		onrevoke,
	}: {
		store: PeopleStore;
		invite: InviteRecord;
		now: number;
		oncopy: (i: InviteRecord) => void;
		onrevoke: (i: InviteRecord) => void;
	} = $props();

	const busy = $derived(!!store.busy[invite.id]);
	const role = $derived(roleLabel(invite.role));
	const by = $derived(
		invite.created_by === store.people?.me
			? m.crew_people_you()
			: ((store.people && nameOf(store.people, invite.created_by)) ?? m.crew_people_someone_gone()),
	);
	/** "in 23 hr": the time left, in the largest whole unit (minutes at least). */
	const left = $derived.by(() => {
		const s = Math.max(60, invite.expires_at - now / 1000);
		return s >= 86_400
			? relative(Math.floor(s / 86_400), "day")
			: s >= 3_600
				? relative(Math.floor(s / 3_600), "hour")
				: relative(Math.floor(s / 60), "minute");
	});
	const title = $derived(
		invite.name ? m.crew_people_invite_for({ name: invite.name }) : m.crew_people_invite_as({ role }),
	);
	const facts = $derived(
		list(
			[
				role,
				...(invite.projects?.length
					? [m.crew_people_only_projects({ projects: projectNames(invite.projects) })]
					: []),
				m.crew_people_invite_expires({ time: left }),
				m.crew_people_invite_by({ name: by }),
			],
			"unit",
		),
	);
</script>

<Row id="crew-people-invite-{invite.id}" label={title} description={facts} stack>
	{#snippet lead()}
		<Link2 size={16} aria-hidden="true" />
	{/snippet}
	{#if invite.state === "locked"}
		<Badge tone="warning" subtle size="sm">{m.crew_people_invite_locked()}</Badge>
	{:else}
		<Button
			size="sm"
			variant="outlined"
			disabled={busy}
			aria-label={m.crew_people_invite_copy_named({ invite: title })}
			onclick={() => oncopy(invite)}
		>
			{m.crew_people_invite_copy()}
		</Button>
	{/if}
	<Button
		size="sm"
		variant="ghost"
		tone="danger"
		disabled={busy}
		aria-label={m.crew_people_invite_revoke_named({ invite: title })}
		onclick={() => onrevoke(invite)}
	>
		{m.crew_people_invite_revoke()}
	</Button>
</Row>
