<!--
  People of a crew server (#1314): the members with their roles and devices, the pending invites, what each role can do and,
  for a member who is not the owner, the same list read-only with their own entry first and Leave this server. Every
  owner-only control stays visible and off, saying who can use it. A server that does not answer shows the last list it
  gave (the page freezes it and says why once).
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { Alert, Button, Dialog, EmptyState, Skeleton, toast } from "@codeatlasdev/ui";
	import { UserPlus } from "@lucide/svelte";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import Art from "#lib/art/Art.svelte";
	import { usePoll, useNow } from "#lib/clock.svelte.ts";
	import InviteDialog from "#lib/crew/invite/InviteDialog.svelte";
	import { inviteFor } from "#lib/crew/invite/inviteFor.svelte.ts";
	import { PeopleStore } from "#lib/crew/people/people.svelte.ts";
	import {
		displayName,
		isOwner,
		losesAnswering,
		ordered,
		projectLabel,
		type Person,
		type PersonDevice,
		type PersonProject,
		type RoleId,
	} from "#lib/crew/people/people.ts";
	import type { InviteRecord } from "#lib/crew/invite/invite.ts";
	import { memberRole } from "#lib/crew/people/roleText.ts";
	import PendingRow from "#lib/crew/settings/serverPage/people/PendingRow.svelte";
	import PersonRow from "#lib/crew/settings/serverPage/people/PersonRow.svelte";
	import RoleTable from "#lib/crew/settings/serverPage/people/RoleTable.svelte";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { relativeTime } from "#lib/i18n/fmt.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey, name, store: given }: { hostKey: string; name: string; store?: PeopleStore } = $props();

	// Made once per section, never from a prop default (a derivation): see BrowsersRow.
	// svelte-ignore state_referenced_locally
	const store = given ?? new PeopleStore(hostKey);
	const clk = useNow(1000);
	const online = $derived(crew.serverOk(hostKey));
	const label = $derived(crewServerLabel(name));
	const people = $derived(store.people);
	const owner = $derived(people ? isOwner(people) : false);
	const list = $derived(people ? ordered(people) : []);
	let inviting = $state(false);
	/** The project the invite opens on, when it was asked for from that project. */
	let invitingTo = $state("");
	$effect(() => {
		const at = inviteFor.at;
		if (!owner || at?.hostKey !== hostKey) return;
		invitingTo = at.id;
		inviting = true;
		inviteFor.at = null;
	});
	const groups = $derived(crew.servers.find((h) => h.key === hostKey)?.groups ?? []);
	/** The Telegram code being shown for a person (`Link Telegram`). */
	let linking = $state<{ name: string; code: string } | null>(null);
	let linkOpen = $state(false);
	/** The button that asked for the code: it is off while the code is fetched, so the dialog cannot remember it as the focus to return to. */
	let linkFrom: HTMLElement | null = null;
	// Set once this person left: every device of theirs is cut off, so nothing is read again (hostd would refuse it).
	let left = $state(false);

	// Read when the section opens and again when the server comes back; one that is down is not asked every few seconds.
	$effect(() => {
		void online;
		if (!left) untrack(() => void store.load());
	});
	// So "connected now", "last active" and a person who joined by an invite show up without a reload.
	usePoll(
		8000,
		() => online && !inviting && !left,
		() => void store.load(),
	);

	// Closing the code (its Close, the corner X or Escape) gives the keyboard back to the button that asked for it.
	let wasOpen = false;
	$effect(() => {
		const open = linkOpen;
		if (wasOpen && !open) requestAnimationFrame(() => linkFrom?.focus());
		wasOpen = open;
	});

	function fail(reason: string | null) {
		if (reason) toast.error(reason);
	}

	async function changeRole(p: Person, role: RoleId) {
		if (role === p.role) return;
		const from = memberRole(p.role) ?? p.role;
		const to = memberRole(role) ?? role;
		const ok = await confirmDialog(m.crew_people_role_confirm({ name: p.name, role: to }), {
			description: losesAnswering(p.role, role)
				? m.crew_people_role_confirm_lowering({ name: p.name, from, to })
				: m.crew_people_role_confirm_raising({ name: p.name, from, to }),
			confirmLabel: m.crew_people_role_confirm_action(),
		});
		if (ok) {
			const failed = await store.setRole(p.id, role);
			if (failed) fail(failed);
			else toast.success(m.crew_people_role_done({ name: p.name, role: to }));
		} else {
			// The picker moved before the answer: read the list again so it shows the role hostd holds.
			void store.load();
		}
	}

	/** Their role in one project, a new project for them, or (`null`) out of it: what they stop seeing is asked first. */
	async function changeProject(p: Person, at: PersonProject, role: RoleId | null) {
		const had = p.projects?.find((x) => x.group === at.group)?.role;
		if (role === had) return;
		const project = projectLabel(at);
		if (role === null || (had && losesAnswering(had, role))) {
			const last = p.projects?.length === 1;
			const to = role ? (memberRole(role) ?? role) : "";
			const ok = await confirmDialog(
				role
					? m.crew_people_project_role_confirm({ name: p.name, project, role: to })
					: m.crew_people_project_out_confirm({ name: p.name, project }),
				{
					description: role
						? m.crew_people_project_role_lowering({ project })
						: last
							? m.crew_people_project_out_last({ server: label })
							: m.crew_people_project_out_hint({ project }),
					confirmLabel: role ? m.crew_people_role_confirm_action() : m.crew_people_project_out_action(),
					destructive: role === null,
				},
			);
			// The picker moved before the answer: read the list again so it shows what hostd holds.
			if (!ok) return void store.load();
		}
		const failed = await store.setProject(p.id, at.group, role);
		if (failed) fail(failed);
		else if (role)
			toast.success(m.crew_people_project_done({ name: p.name, project, role: memberRole(role) ?? role }));
		else marked("removed").success(m.crew_people_project_out_done({ name: p.name, project }));
	}

	async function removePerson(p: Person) {
		const devices = p.devices?.length ?? 0;
		const ok = await confirmDialog(m.crew_people_remove_confirm({ name: p.name, server: label }), {
			description: m.crew_people_remove_hint({ count: devices }),
			confirmLabel: m.crew_people_remove(),
			destructive: true,
		});
		if (!ok) return;
		const failed = await store.remove(p.id);
		if (failed) fail(failed);
		else marked("removed").success(m.crew_people_removed({ name: p.name }));
	}

	async function revokeDevice(p: Person, d: PersonDevice) {
		const mine = p.id === store.people?.me;
		const ok = await confirmDialog(
			m.crew_people_device_revoke_confirm({ device: d.name || d.node_id.slice(0, 8) }),
			{
				description: mine
					? m.crew_people_device_revoke_mine()
					: m.crew_people_device_revoke_theirs({ name: p.name }),
				confirmLabel: m.crew_people_device_revoke(),
				destructive: true,
			},
		);
		if (!ok) return;
		const failed = await store.revokeDevice(d.node_id);
		if (failed) fail(failed);
		else toast.success(m.crew_people_device_revoked());
	}

	async function linkTelegram(p: Person) {
		linkFrom = document.activeElement instanceof HTMLElement ? document.activeElement : null;
		const r = await store.telegramCode(p.id);
		if ("error" in r) return fail(r.error);
		linking = { name: displayName(p), code: r.code };
		linkOpen = true;
	}

	async function leave() {
		const ok = await confirmDialog(m.crew_people_leave_confirm({ server: label }), {
			description: m.crew_people_leave_hint({ server: label }),
			confirmLabel: m.crew_people_leave(),
			destructive: true,
		});
		if (!ok) return;
		const failed = await store.leave();
		if (failed) return fail(failed);
		left = true;
		toast.success(m.crew_people_left({ server: label }));
		// Every device of theirs is cut off, this computer included: the server leaves this computer's list.
		await crew.removeServer(hostKey).catch(() => {});
		crewNav.closePanel();
	}

	async function copyLink(i: InviteRecord) {
		const r = await store.link(i.id);
		if ("error" in r) return fail(r.error);
		try {
			await navigator.clipboard.writeText(r.link);
			// A card: it also says what stopped working, which does not fit beside a button.
			marked("copied").success(m.crew_people_invite_copied());
		} catch {
			// The clipboard is closed to this window: show the link so it can still be copied by hand.
			toast.error(m.crew_people_invite_copy_failed({ link: r.link }));
		}
	}

	async function revokeInvite(i: InviteRecord) {
		const ok = await confirmDialog(m.crew_people_invite_revoke_confirm(), {
			description: m.crew_people_invite_revoke_hint(),
			confirmLabel: m.crew_people_invite_revoke(),
			destructive: true,
		});
		if (!ok) return;
		const failed = await store.revokePending(i.id);
		if (failed) fail(failed);
		else toast.success(m.crew_people_invite_revoked());
	}

	const nobodyYet = $derived(
		owner && people !== null && !people.active && (store.invites?.length ?? 0) === 0,
	);
</script>

{#if !store.loaded}
	<Group title={m.crew_people_members()}>
		{#each [0, 1] as i (i)}
			<Row label=""><Skeleton variant="rounded" width="100%" height={28} /></Row>
		{/each}
	</Group>
{:else if store.support === "no"}
	<EmptyState
		title={m.crew_people_unsupported_title()}
		description={m.crew_people_unsupported_hint({ name: label })}
	>
		{#snippet art()}<Art scene="server-old" />{/snippet}
		{#snippet actions()}
			<Button variant="outlined" onclick={() => crewNav.openSettings({ hostKey, section: "overview" })}>
				{m.crew_people_unsupported_action()}
			</Button>
		{/snippet}
	</EmptyState>
{:else if !people}
	<Alert severity="error" title={m.crew_people_error_title({ name: label })}>
		{store.error}
		<Button size="sm" variant="outlined" disabled={!online} onclick={() => void store.load()}>
			{m.common_action_retry()}
		</Button>
	</Alert>
{:else}
	{#if store.stale && store.readAt}
		<Alert severity="info" title={m.crew_people_last_known({ time: relativeTime(store.readAt, clk.now) })}>
			{store.error}
		</Alert>
	{/if}

	<Group
		title={m.crew_people_members()}
		description={owner
			? m.crew_people_members_owner_hint()
			: m.crew_people_members_member_hint({ server: label })}
	>
		{#each list as person (person.id)}
			<PersonRow
				{store}
				{person}
				{groups}
				now={clk.now}
				onrole={(p, r) => void changeRole(p, r)}
				onproject={(p, at, r) => void changeProject(p, at, r)}
				onremove={(p) => void removePerson(p)}
				onrevoke={(p, d) => void revokeDevice(p, d)}
				onleave={() => void leave()}
				ontelegram={(p) => void linkTelegram(p)}
			/>
		{/each}
		<Row
			id="crew-people-invite"
			label={m.crew_people_invite_label()}
			description={nobodyYet
				? m.crew_people_empty_hint({ server: label })
				: owner
					? m.crew_people_invite_hint({ server: label })
					: m.crew_people_owner_only({ server: label })}
		>
			<Button
				size="sm"
				disabled={!owner || !online || !store.canInvite}
				onclick={() => {
					invitingTo = "";
					inviting = true;
				}}
			>
				{#snippet leading()}<UserPlus size={14} aria-hidden="true" />{/snippet}
				{m.crew_people_invite_action()}
			</Button>
		</Row>
	</Group>

	{#if owner && store.canInvite && (store.invites?.length || store.invitesError)}
		<Group title={m.crew_people_pending()} description={m.crew_people_pending_hint()}>
			{#if store.invitesError}
				<Row label={m.crew_people_pending_error()} description={store.invitesError} />
			{/if}
			{#each store.invites ?? [] as invite (invite.id)}
				<PendingRow
					{store}
					{invite}
					now={clk.now}
					oncopy={(i) => void copyLink(i)}
					onrevoke={(i) => void revokeInvite(i)}
				/>
			{/each}
		</Group>
	{/if}

	{#if people.roles.length > 0}
		<Group title={m.crew_people_roles_title()} description={m.crew_people_roles_hint()}>
			<RoleTable roles={people.roles} />
		</Group>
	{/if}
{/if}

<Dialog
	bind:open={linkOpen}
	title={m.crew_people_telegram_title({ name: linking?.name ?? "" })}
	description={m.crew_people_telegram_hint({ code: linking?.code ?? "", name: linking?.name ?? "" })}
>
	<p class="code" aria-label={m.crew_people_telegram_code()}>{linking?.code}</p>
	{#snippet actions()}
		<Button variant="ghost" onclick={() => (linkOpen = false)}>{m.common_action_close()}</Button>
	{/snippet}
</Dialog>

{#if owner}
	<InviteDialog
		bind:open={inviting}
		server={hostKey}
		project={invitingTo}
		onCreated={() => void store.loadInvites()}
	/>
{/if}

<style>
	.code {
		margin: 8px 0 0;
		font: 600 28px/1 var(--ca-font-mono, monospace);
		letter-spacing: 0.18em;
		font-variant-numeric: tabular-nums;
		color: var(--ca-text-primary);
	}
</style>
