<!--
  CrewmateProfile: a crewmate as a character you know, and everything about it editable in place. A page over the crew
  workspace (not a modal): the living face (click to change its look), name and role as inline fields, its project,
  engine, model and behaviour, what it has been doing, what it has learned and how else to reach it. The deep sections
  (automations, engine provider, memory text, usage, audit...) are the settings dialog, opened from here on the same
  state (`CrewmateSettings`), so nothing is edited in two places.
-->
<script lang="ts">
	import { tick, untrack } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { ArrowLeft, Pencil, Settings } from "@lucide/svelte";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import CrewmateEditor from "#lib/crew/CrewmateEditor.svelte";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import type { CrewmateState as FaceState } from "#lib/crew/crewmateFace.ts";
	import { nameTaken } from "#lib/crew/crewSetup.ts";
	import { normalizeLook, type CrewmateLook } from "#lib/crew/look.ts";
	import InlineField from "#lib/crew/profile/InlineField.svelte";
	import { checkName, NAME_MAX } from "#lib/crew/profile/name.ts";
	import ProfileEngine from "#lib/crew/profile/ProfileEngine.svelte";
	import ProfileMemory from "#lib/crew/profile/ProfileMemory.svelte";
	import ProfileReach from "#lib/crew/profile/ProfileReach.svelte";
	import ProfileWork from "#lib/crew/profile/ProfileWork.svelte";
	import BehaviourCard from "#lib/crew/settings/BehaviourCard.svelte";
	import CrewmateSettingsDialog from "#lib/crew/settings/CrewmateSettingsDialog.svelte";
	import type { SectionId } from "#lib/crew/settings/dialogSections.ts";
	import ProjectCard from "#lib/crew/settings/ProjectCard.svelte";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import "#lib/crew/settings/settings.css";
	import { crewServerLabel } from "#lib/crew/sshTarget.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { ProfileFocus } from "#lib/crew/workspace/navigate.svelte.ts";

	let {
		hostKey,
		crewmateId,
		focus,
		onclose,
	}: {
		hostKey: string;
		crewmateId: string;
		/** The field that gets the cursor when the page opens (Rename = "name"); "look" opens the look editor; "project"
		 *  brings the project card into view (a task refused for its folder); a settings section opens the dialog on it. */
		focus?: ProfileFocus;
		onclose: () => void;
	} = $props();

	const crewmate = $derived(
		crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === crewmateId),
	);
	const server = $derived(crew.servers.find((h) => h.key === hostKey));
	const settings = new CrewmateSettings();

	const agentLabel = $derived(
		crewmate
			? (agents.list.find((a) => a.id === crewmate.agent)?.label ??
					builtinAgent(crewmate.agent)?.label ??
					crewmate.agent)
			: "",
	);
	const faceState = $derived<FaceState>(
		crewmate?.state === "needs_you" ? "needs_you" : crewmate?.state === "working" ? "working" : "idle",
	);
	const status = $derived(crewmate ? crew.statusOf(hostKey, crewmate) : "active");

	// ─── fields follow the store ─────────────────────────────────────────────

	// The page shows the crewmate it was opened for: that one is the selected one (its tasks, memory and usage are read
	// for the selection), the fields start from its record, and every later refresh updates the fields nobody has typed in.
	let openedFor = "";
	$effect(() => {
		const c = crewmate;
		if (!c) return;
		untrack(() => {
			const key = `${hostKey}/${c.id}`;
			if (openedFor === key) return settings.sync(c);
			openedFor = key;
			if (crew.selected?.hostKey !== hostKey || crew.selected.crewmateId !== c.id)
				void crew.select(hostKey, c.id);
			settings.open(c);
		});
	});

	// What it learned while the page was open (a task ends): read the memory again, leaving a line being edited alone.
	$effect(() => {
		void crewmate?.last?.ts;
		untrack(() => {
			if (openedFor) void settings.loadMemory(true);
		});
	});

	// The crewmate was deleted (from its settings, a phone, another window): nothing left to show.
	let seen = false;
	$effect(() => {
		if (crewmate) seen = true;
		else if (seen) onclose();
	});

	// ─── focus ───────────────────────────────────────────────────────────────

	let nameEl = $state<HTMLInputElement | HTMLTextAreaElement>();
	let roleEl = $state<HTMLInputElement | HTMLTextAreaElement>();
	let lookOpen = $state(false);
	let projectEl = $state<HTMLElement>();
	let focused = "";
	$effect(() => {
		if (!crewmate || !focus || focused === `${crewmateId}/${focus}`) return;
		focused = `${crewmateId}/${focus}`;
		if (focus === "look") lookOpen = true;
		else if (focus === "project")
			void tick().then(() => projectEl?.scrollIntoView({ block: "center", behavior: "smooth" }));
		else if (focus === "name" || focus === "role")
			void tick().then(() => {
				const el = focus === "name" ? nameEl : roleEl;
				el?.focus();
				el?.select();
			});
		else openSettings(focus);
	});

	// ─── name ────────────────────────────────────────────────────────────────

	const nameDirty = $derived(settings.name !== settings.nameSaved);
	const nameCheck = $derived(checkName(settings.name));
	// The other crewmates of this server: two with one name cannot be told apart in the sidebar, mentions or notifications.
	const others = $derived((server?.crewmates ?? []).filter((c) => c.id !== crewmateId).map((c) => c.name));
	const nameError = $derived(
		!nameDirty
			? ""
			: !nameCheck.ok
				? nameCheck.reason === "empty"
					? m.crew_profile_name_empty()
					: m.crew_profile_name_long({ count: nameCheck.count, max: NAME_MAX })
				: nameTaken(nameCheck.name, others)
					? m.crew_recruit_error_name_taken({ name: nameCheck.name })
					: "",
	);

	// ─── look, settings dialog ───────────────────────────────────────────────

	// The editor stays open while this runs and shows the failure itself: the person's edit is not lost on a refusal.
	const saveLook = (look: CrewmateLook) => crew.updateCrewmate(hostKey, crewmateId, { look });

	let settingsOpen = $state(false);
	let section = $state<SectionId>("automations");
	function openSettings(at: SectionId = "automations") {
		section = at;
		settingsOpen = true;
	}

	function keydown(e: KeyboardEvent) {
		if (e.key === "Escape" && !e.defaultPrevented && !settingsOpen && !lookOpen) onclose();
	}
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
	data-ground
	class="profile crewmate-settings"
	aria-label={crewmate ? m.crew_profile_title({ name: crewmate.name }) : undefined}
	onkeydown={keydown}
>
	<header class="bar">
		<Button size="sm" variant="ghost" onclick={onclose}>
			{#snippet leading()}<ArrowLeft size={14} aria-hidden="true" />{/snippet}
			{m.common_action_back()}
		</Button>
		{#if crewmate}
			<span class="bar-actions">
				<Button size="sm" variant="ghost" onclick={() => void crewNav.openChat(hostKey, crewmateId)}>
					{m.crew_profile_open_chat()}
				</Button>
				<Button size="sm" variant="outlined" onclick={() => openSettings()}>
					{#snippet leading()}<Settings size={14} aria-hidden="true" />{/snippet}
					{m.crew_settings_crewmate_dialog_settings()}
				</Button>
			</span>
		{/if}
	</header>

	{#if !crewmate}
		<p class="gone">{m.crew_profile_gone()}</p>
	{:else}
		<div class="scroll">
			<div class="page">
				<div class="hero">
					<button
						class="face"
						aria-label={m.crew_settings_nav_customize_look()}
						title={m.crew_settings_nav_customize_look()}
						onclick={() => (lookOpen = true)}
					>
						<CrewmateFace seed={crewmate.id} look={crewmate.look} state={faceState} size={112} track />
						<span class="face-edit" aria-hidden="true"><Pencil size={12} /></span>
					</button>
					<div class="who">
						<div class="name-line">
							<InlineField
								bind:value={settings.name}
								bind:el={nameEl}
								class="name"
								label={m.crew_profile_name_label()}
								dirty={nameDirty}
								invalid={nameError !== ""}
								describedby="profile-name-note"
								onsave={() => void settings.saveName(crewmate, others)}
								onrevert={() => settings.revertName()}
							/>
							<SaveStatus field={settings.nameField} />
						</div>
						{#if nameError}<p class="error" role="alert">{nameError}</p>{/if}
						<p class="note" id="profile-name-note">
							<span class="mono">{m.crew_profile_id({ id: crewmate.id })}</span>
							· {m.crew_profile_name_note()}
						</p>
						<div class="role-line">
							<InlineField
								bind:value={settings.role}
								bind:el={roleEl}
								multiline
								class="role"
								label={m.crew_recruit_field_role()}
								placeholder={m.crew_profile_role_placeholder()}
								dirty={settings.role !== settings.roleSaved}
								onsave={() => void settings.saveRole(crewmate)}
								onrevert={() => settings.revertRole()}
							/>
							<SaveStatus field={settings.roleField} />
						</div>
						<p class="status" data-state={crewmate.state}>
							<span class="dot" aria-hidden="true"></span>
							{#if crewmate.state === "working"}
								{m.crew_chat_header_working()}
							{:else if crewmate.state === "needs_you"}
								{m.crew_chat_header_needs_you()}
							{:else if status === "paused"}
								{m.crew_status_paused()}
							{:else if status === "archived"}
								{m.crew_status_archived()}
							{:else}
								{agentLabel}
							{/if}
							{#if server?.name}<span class="where">· {crewServerLabel(server.name)}</span>{/if}
						</p>
					</div>
				</div>

				<div bind:this={projectEl}><ProjectCard {crewmate} {hostKey} /></div>
				<ProfileEngine {crewmate} {settings} {agentLabel} {hostKey} />
				<BehaviourCard {crewmate} {settings} />

				<ProfileWork
					{crewmate}
					{settings}
					onopen={(taskId) => void crewNav.openChat(hostKey, crewmateId, taskId)}
				/>
				<ProfileMemory {crewmate} {settings} />
				<ProfileReach
					{crewmate}
					{hostKey}
					onautomations={() => openSettings("automations")}
					onserver={(section) => crewNav.openSettings({ hostKey, section })}
				/>
			</div>
		</div>

		<CrewmateSettingsDialog bind:open={settingsOpen} {settings} {section} />
		<!-- Outside the scrolling page so the editor is not trapped by its animation (as in the settings dialog before). -->
		<CrewmateEditor
			bind:open={lookOpen}
			look={normalizeLook(crewmate.look, crewmate.id)}
			seed={crewmate.id}
			onsave={saveLook}
		/>
	{/if}
</section>

<style>
	.profile {
		position: relative;
		flex: 1;
		min-height: 0;
		display: flex;
		flex-direction: column;
		background: var(--ca-surface-base);
	}
	.bar {
		flex: none;
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px 12px;
	}
	.bar-actions {
		display: inline-flex;
		gap: 6px;
	}
	.gone {
		margin: 0;
		padding: 40px;
		text-align: center;
		color: var(--ca-text-secondary);
		font-size: 14px;
	}
	.scroll {
		flex: 1;
		min-height: 0;
		overflow-y: auto;
	}
	.page {
		max-width: 760px;
		margin: 0 auto;
		padding: 8px 28px 48px;
		display: flex;
		flex-direction: column;
		gap: 24px;
	}
	.hero {
		display: flex;
		gap: 24px;
		align-items: flex-start;
	}
	.face {
		position: relative;
		flex: none;
		padding: 0;
		border: 0;
		background: none;
		border-radius: 50%;
		cursor: pointer;
	}
	.face::after {
		content: "";
		position: absolute;
		inset: -4px;
		border-radius: 50%;
		border: 2px solid transparent;
		transition: border-color 120ms;
		pointer-events: none;
	}
	.face:hover::after {
		border-color: color-mix(in oklab, var(--ca-brand-main) 55%, transparent);
	}
	.face:focus-visible {
		outline: 2px solid var(--ca-focus-ring);
		outline-offset: 4px;
	}
	.face-edit {
		position: absolute;
		right: 0;
		bottom: 0;
		display: inline-grid;
		place-items: center;
		width: 26px;
		height: 26px;
		border-radius: 50%;
		background: var(--ca-surface-raised, var(--ca-surface-base));
		border: 1px solid var(--ca-outline-subtle);
		color: var(--ca-text-primary);
		box-shadow: 0 1px 3px rgb(0 0 0 / 0.35);
	}
	.face:hover .face-edit,
	.face:focus-visible .face-edit {
		background: var(--ca-brand-main);
		color: var(--ca-brand-contrast);
	}
	.who {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	.name-line,
	.role-line {
		display: flex;
		align-items: baseline;
		gap: 8px;
	}
	.name-line :global(.name) {
		font-size: 26px;
		font-weight: 650;
		line-height: 1.2;
	}
	.role-line :global(.role) {
		font-size: 14px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	.error {
		margin: 0;
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
	.note {
		margin: 0;
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.mono {
		font-family: var(--ca-font-mono, ui-monospace, monospace);
		user-select: text;
	}
	.status {
		margin: 2px 0 0;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-text-secondary);
	}
	.status[data-state="working"] .dot {
		background: var(--ca-brand-main);
	}
	.status[data-state="needs_you"] .dot {
		background: var(--ca-semantic-warning, #e67700);
	}
	.where {
		color: var(--ca-text-secondary);
	}
</style>
