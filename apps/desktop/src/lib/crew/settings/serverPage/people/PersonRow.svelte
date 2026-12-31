<!--
  One person of a crew server: initials, name, role, GitHub login, when they joined, who invited them and when they were last
  active; under it their devices with Revoke device. The owner changes a member's role (a Select) and removes them; a member
  who is not the owner sees the same row read-only and acts only on their own devices. Somebody who is here for some projects
  has one Select per project (their role in it, or out of it) and a way to give them another.
-->
<script lang="ts">
	import { Avatar, Badge, Button, DropdownMenu, DropdownMenuItem, Select } from "@codeatlasdev/ui";
	import { dateTime, list, relativeTime } from "#lib/i18n/fmt.ts";
	import type { PeopleStore } from "#lib/crew/people/people.svelte.ts";
	import {
		GIVABLE,
		displayName,
		canChangeRole,
		canRemove,
		canRevoke,
		nameOf,
		projectLabel,
		type Person,
		type PersonDevice,
		type PersonProject,
		type RoleId,
	} from "#lib/crew/people/people.ts";
	import { roleLabel } from "#lib/crew/people/roleText.ts";
	import Row from "#lib/settings/Row.svelte";
	import DeviceLine from "#lib/crew/settings/serverPage/people/DeviceLine.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		store,
		person,
		now,
		groups = [],
		onrole,
		onproject,
		onremove,
		onrevoke,
		onleave,
		ontelegram,
	}: {
		store: PeopleStore;
		person: Person;
		now: number;
		/** The projects of the server: what somebody who is here for some can still be given. */
		groups?: readonly { id: string; name: string }[];
		onrole: (p: Person, role: RoleId) => void;
		onproject: (p: Person, project: PersonProject, role: RoleId | null) => void;
		onremove: (p: Person) => void;
		onrevoke: (p: Person, d: PersonDevice) => void;
		onleave: () => void;
		ontelegram: (p: Person) => void;
	} = $props();

	const people = $derived(store.people!);
	const me = $derived(person.id === people.me);
	const busy = $derived(!!store.busy[person.id]);
	const online = $derived(person.devices?.some((d) => d.connected) ?? false);
	const label = $derived(displayName(person));

	// The facts under the name, in the order the issue lists them. Each is one sentence fragment of its own message.
	const facts = $derived.by(() => {
		const out: string[] = [];
		out.push(
			person.github ? m.crew_people_github({ login: person.github.login }) : m.crew_people_no_github(),
		);
		if (person.created_at > 0)
			out.push(m.crew_people_joined({ date: dateTime(person.created_at * 1000, { dateStyle: "medium" }) }));
		if (person.invited_by) {
			const who = person.invited_by === people.me ? m.crew_people_you() : nameOf(people, person.invited_by);
			out.push(m.crew_people_invited_by({ name: who ?? m.crew_people_someone_gone() }));
		}
		if (person.channels && person.channels.telegram + person.channels.push === 0)
			out.push(m.crew_people_no_channel());
		out.push(
			person.last_active !== undefined
				? m.crew_people_active({ time: relativeTime(person.last_active * 1000, now) })
				: m.crew_people_never_active(),
		);
		return out;
	});
	const roleOptions = $derived(GIVABLE.map((r) => ({ value: r, label: roleLabel(r) })));
	const OUT = "out";
	const others = $derived(groups.filter((g) => !person.projects?.some((p) => p.group === g.id)));
	const change = $derived(canChangeRole(people, person));
	const revocable = $derived(canRevoke(people, person));
</script>

<Row id={me ? "crew-people" : undefined} {label} description={list(facts, "unit")} stack>
	{#snippet lead()}
		<Avatar alt={label} size="sm" decorative status={online ? "online" : undefined} />
	{/snippet}
	<span class="badges">
		{#if me}<Badge tone="brand" subtle size="sm">{m.crew_people_you()}</Badge>{/if}
		{#if person.projects}
			{#each person.projects as p (p.group)}
				{@const project = projectLabel(p)}
				{#if change}
					<span class="project">
						<Select
							size="sm"
							aria-label={m.crew_people_role_in({ name: label, project })}
							value={p.role}
							options={[
								...GIVABLE.map((r) => ({
									value: r,
									label: m.crew_people_project_role({ project, role: roleLabel(r) }),
								})),
								{ value: OUT, label: m.crew_people_project_out({ project }) },
							]}
							disabled={busy}
							onchange={(v) => onproject(person, p, v === OUT ? null : (v as RoleId))}
						/>
					</span>
				{:else}
					<Badge tone="neutral" subtle size="sm">
						{m.crew_people_project_role({ project, role: roleLabel(p.role) })}
					</Badge>
				{/if}
			{/each}
			{#if change && others.length}
				<DropdownMenu align="end">
					{#snippet triggerChild(props)}
						<Button
							{...props}
							size="sm"
							variant="outlined"
							disabled={busy}
							aria-label={m.crew_people_project_add_named({ name: label })}
						>
							{m.crew_people_project_add()}
						</Button>
					{/snippet}
					{#each others as g (g.id)}
						<DropdownMenuItem
							onclick={() => onproject(person, { group: g.id, name: g.name, role: person.role }, person.role)}
						>
							{m.crew_people_project_role({ project: g.name, role: roleLabel(person.role) })}
						</DropdownMenuItem>
					{/each}
				</DropdownMenu>
			{/if}
		{:else if change}
			<span class="select">
				<Select
					size="sm"
					aria-label={m.crew_people_role_of({ name: label })}
					value={person.role}
					options={roleOptions}
					disabled={busy}
					onchange={(v) => onrole(person, v as RoleId)}
				/>
			</span>
		{:else}
			<Badge tone={person.role === "owner" ? "info" : "neutral"} subtle size="sm">
				{roleLabel(person.role)}
			</Badge>
		{/if}
		<!-- A Telegram chat is told of the whole crew: not for somebody who sees some projects. -->
		{#if change && !person.projects}
			<Button
				size="sm"
				variant="outlined"
				disabled={!!store.busy[`tg-${person.id}`]}
				aria-label={m.crew_people_telegram_named({ name: label })}
				onclick={() => ontelegram(person)}
			>
				{m.crew_people_telegram()}
			</Button>
		{/if}
		{#if canRemove(people, person)}
			<Button
				size="sm"
				variant="ghost"
				tone="danger"
				disabled={busy}
				aria-label={m.crew_people_remove_named({ name: label })}
				onclick={() => onremove(person)}
			>
				{m.crew_people_remove()}
			</Button>
		{:else if me && person.id !== "owner"}
			<Button size="sm" variant="ghost" tone="danger" disabled={!!store.busy.leave} onclick={onleave}>
				{m.crew_people_leave()}
			</Button>
		{/if}
	</span>
	{#snippet below()}
		{#if person.devices !== undefined}
			{#if person.devices.length > 0}
				<ul class="devices" aria-label={m.crew_people_devices_of({ name: label })}>
					{#each person.devices as d (d.node_id)}
						<DeviceLine
							device={d}
							{now}
							canRevoke={revocable}
							busy={!!store.busy[d.node_id]}
							onrevoke={(dev) => onrevoke(person, dev)}
						/>
					{/each}
				</ul>
			{:else}
				<p class="none">{m.crew_people_no_devices()}</p>
			{/if}
		{/if}
	{/snippet}
</Row>

<style>
	.badges {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
		justify-content: flex-start;
	}
	.select {
		width: 130px;
	}
	.project {
		width: 190px;
	}
	.devices {
		list-style: none;
		margin: 0;
		padding: 0 0 0 40px;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.none {
		margin: 0;
		padding-left: 40px;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
</style>
