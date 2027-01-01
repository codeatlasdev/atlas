<script module lang="ts">
	import { marked, undoAction } from "#lib/shell/notice.svelte.ts";
	import type { CustomAgentEntry } from "#lib/settings/customAgents.ts";

	/** Shared by every mount: an Undo pressed after Settings was closed and reopened writes over the same list. */
	let custom = $state<CustomAgentEntry[]>([]);

	/** The agent being added: what was typed outlives the settings page. */
	const empty = { name: "", command: "", args: "", resume: "", env: "" };
	let form = $state({ ...empty });
</script>

<script lang="ts">
	import { Button, SegmentedControl, Select, Switch, TextArea, TextField, toast } from "@codeatlasdev/ui";
	import { Trash2, Plus } from "@lucide/svelte";
	import { onMount } from "svelte";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { api, errText } from "#lib/api.ts";
	import { prefs } from "#lib/chat/prefs.svelte.ts";
	import { openChoices, setOpenAs, type OpenAs } from "#lib/projectChat/chats.svelte.ts";
	import { agents } from "#lib/stores/agents.svelte.ts";
	import { useHold } from "#lib/settings/hold.ts";
	import { quick } from "#lib/stores/quick.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import More from "#lib/settings/More.svelte";
	import Row from "#lib/settings/Row.svelte";
	import LoadError from "#lib/settings/LoadError.svelte";
	import TextInput from "#lib/settings/TextInput.svelte";
	import { customAgentEntry, readCustomAgents } from "#lib/settings/customAgents.ts";
	import { m } from "#lib/i18n/m.ts";

	let permissions = $state("manual");
	let openAs = $state<Record<string, OpenAs>>({});
	let args = $state<Record<string, string>>({});
	let formError = $state("");

	async function saveCustom(next: CustomAgentEntry[]) {
		custom = next;
		const saved = await api.settingsPatch({ customAgents: next.length ? next : null }).then(
			() => true,
			(e) => (toast.error(errText(e)), false),
		);
		await agents.refresh();
		return saved;
	}

	function removed(name: string, undo: () => Promise<boolean>) {
		marked("removed").info(m.settings_agents_agent_removed({ name }), {
			action: undoAction(m.common_action_undo(), m.shell_toasts_undone(), undo),
		});
	}

	function removeCustom(c: CustomAgentEntry) {
		const at = custom.indexOf(c);
		void saveCustom(custom.filter((x) => x !== c));
		removed(c.label, () => saveCustom(custom.toSpliced(at, 0, c)));
	}

	function removeQuick(id: string) {
		const at = quick.list.findIndex((x) => x.id === id);
		const [q] = quick.list.splice(at, 1);
		void saveQuick();
		removed(q.label, () => {
			quick.list.splice(at, 0, q);
			return saveQuick();
		});
	}

	async function addCustom() {
		const r = customAgentEntry(
			form,
			agents.list.map((a) => a.id),
		);
		if (!r.ok) {
			formError = r.error;
			return;
		}
		formError = "";
		form = { ...empty };
		await saveCustom([...custom, r.entry]);
	}

	let loadError = $state<string | null>(null);

	const hold = useHold();
	async function load() {
		try {
			const s = await api.settings();
			permissions = (s.agentPermissions as string) ?? "manual";
			args = (s.agentArgs as Record<string, string>) ?? {};
			custom = readCustomAgents(s.customAgents);
			openAs = await openChoices();
		} catch (e) {
			loadError = errText(e);
		}
	}
	onMount(() => hold(load()));

	const save = (patch: Record<string, unknown>) =>
		api.settingsPatch(patch).catch((e) => toast.error(errText(e)));
	const saveQuick = () =>
		quick.save().then(
			() => true,
			(e) => (toast.error(errText(e)), false),
		);
</script>

{#if loadError}
	<LoadError what="agents" error={loadError} />
{/if}

<Group title={m.settings_agents_agent_coding_agents()}>
	{#each agents.list as a (a.id)}
		<Row
			label={a.label}
			description={a.installed
				? (a.version ?? a.path ?? m.settings_agents_agent_installed())
				: m.settings_agents_agent_not_installed()}
		/>
	{/each}
	{#each agents.list.filter((a) => a.installed && a.chat) as a (a.id)}
		<Row label={m.project_chat_opens_as({ agent: a.label })} description={m.project_chat_opens_description()}>
			<SegmentedControl
				size="sm"
				aria-label={m.project_chat_opens_as({ agent: a.label })}
				value={openAs[a.id] ?? "terminal"}
				items={[
					{ value: "chat", label: m.project_chat_first_chat() },
					{ value: "terminal", label: m.project_chat_first_terminal() },
				]}
				onchange={(as) => {
					openAs[a.id] = as as OpenAs;
					void setOpenAs(a.id, openAs[a.id]!);
				}}
			/>
		</Row>
	{/each}
	<Row
		id="agent-default"
		label={m.settings_agents_agent_default_agent()}
		description={m.settings_agents_agent_default_description()}
	>
		<div class="select">
			<Select
				size="sm"
				value={agents.defaultAgent}
				options={[
					...agents.list.filter((a) => a.installed).map((a) => ({ value: a.id, label: a.label })),
					{ value: "blank", label: m.settings_agents_agent_default_blank() },
				]}
				onchange={(v) => agents.setDefault(v)}
			/>
		</div>
	</Row>
	<Row
		id="agent-permissions"
		label={m.settings_agents_agent_tool_approval()}
		description={m.settings_agents_agent_approval_description()}
	>
		<SegmentedControl
			aria-label={m.settings_agents_agent_tool_approval()}
			size="sm"
			value={permissions}
			items={[
				{ value: "manual", label: m.chat_mode_ask() },
				{ value: "yolo", label: m.crew_permission_mode_bypass() },
			]}
			onchange={(v) => {
				permissions = v;
				save({ agentPermissions: v });
			}}
		/>
	</Row>
	<More>
		<Row label={m.chat_keep_steps_open()} description={m.chat_keep_steps_open_description()}>
			<Switch
				aria-label={m.chat_keep_steps_open()}
				bind:checked={() => prefs.keepOpen, (v) => (prefs.keepOpen = v)}
			/>
		</Row>
		{#each agents.list.filter((a) => a.installed) as a (a.id)}
			<Row
				id={a.id === agents.list.find((x) => x.installed)?.id ? "agent-args" : undefined}
				label={m.settings_agents_agent_args_label({ label: a.label })}
				description={m.settings_agents_agent_args_description({ label: a.label })}
			>
				<TextInput
					mono
					label={m.settings_agents_agent_args_label({ label: a.label })}
					value={args[a.id] ?? ""}
					onchange={(v) => {
						args[a.id] = v;
						save({ agentArgs: { ...args } });
					}}
				/>
			</Row>
		{/each}
	</More>
</Group>

<Group
	title={m.settings_agents_agent_custom_agents()}
	description={m.settings_agents_agent_custom_description({
		key: shortcutFor("atlas::NewAgentSession") ?? m.shell_commands_new_agent_session(),
	})}
>
	{#each custom as c (c.id)}
		<Row label={c.label} description={[c.command, ...c.args].join(" ")}>
			<button
				class="rm"
				aria-label={m.settings_agents_agent_remove_label({ label: c.label })}
				onclick={() => removeCustom(c)}
			>
				<Trash2 size={14} />
			</button>
		</Row>
	{/each}
	<More label={m.settings_agents_agent_add_agent()}>
		<div data-setting="agent-custom" class="custom">
			<!-- i18n-ignore: a product name used as an example -->
			<TextField label={m.settings_agents_agent_name()} placeholder="OpenCode" bind:value={form.name} />
			<!-- i18n-ignore: a command name used as an example -->
			<TextField label={m.settings_agents_agent_command()} placeholder="opencode" bind:value={form.command} />
			<!-- i18n-ignore: a flag example, not prose -->
			<TextField
				label={m.settings_agents_agent_arguments()}
				placeholder="--model gpt-5"
				bind:value={form.args}
			/>
			<!-- i18n-ignore: a flag with a placeholder, not prose -->
			<TextField
				label={m.settings_agents_agent_resume_arguments()}
				placeholder="--session {'{session}'}"
				bind:value={form.resume}
			/>
			<TextArea
				label={m.settings_agents_agent_environment()}
				placeholder={m.settings_agents_agent_environment_placeholder()}
				rows={2}
				bind:value={form.env}
			/>
			{#if formError}<p class="err" role="alert">{formError}</p>{/if}
			<div>
				<Button size="sm" variant="outlined" onclick={addCustom}
					>{#snippet leading()}<Plus size={14} />{/snippet} {m.settings_agents_agent_add_agent()}</Button
				>
			</div>
		</div>
	</More>
</Group>

<Group
	title={m.settings_agents_agent_quick_commands()}
	description={m.settings_agents_agent_quick_description()}
>
	<div class="quick-list">
		{#each quick.list as q (q.id)}
			<div class="quick" data-setting={q === quick.list[0] ? "quick" : undefined}>
				<TextField label={m.settings_agents_agent_quick_name()} bind:value={q.label} onchange={saveQuick} />
				<TextField
					label={q.kind === "prompt"
						? m.settings_agents_agent_quick_prompt()
						: m.settings_agents_agent_quick_command()}
					bind:value={q.command}
					onchange={saveQuick}
				/>
				<Select
					label={m.settings_agents_agent_quick_kind()}
					value={q.kind}
					options={[
						{ value: "terminal", label: m.settings_agents_agent_quick_kind_terminal() },
						{ value: "prompt", label: m.capture_quick_page_send_to_agent() },
					]}
					onchange={(v) => {
						q.kind = v as typeof q.kind;
						saveQuick();
					}}
				/>
				<Select
					label={m.settings_agents_agent_quick_scope()}
					value={q.scope}
					options={[
						{ value: "global", label: m.settings_agents_agent_quick_scope_all() },
						...store.projects.filter((p) => !p.parent).map((p) => ({ value: p.id, label: p.name })),
					]}
					onchange={(v) => {
						q.scope = v;
						saveQuick();
					}}
				/>
				<button
					class="rm"
					aria-label={m.settings_agents_agent_quick_remove()}
					onclick={() => removeQuick(q.id)}
				>
					<Trash2 size={14} />
				</button>
			</div>
		{/each}
	</div>
	<Row
		id={quick.list.length ? undefined : "quick"}
		label={m.settings_agents_agent_quick_add_label()}
		description={quick.list.length ? undefined : m.settings_agents_agent_quick_add_hint()}
	>
		<Button
			size="sm"
			variant="glass"
			onclick={() => {
				quick.add();
				saveQuick();
			}}
		>
			{#snippet leading()}<Plus size={13} />{/snippet}
			{m.settings_agents_agent_quick_add_button()}
		</Button>
	</Row>
</Group>

<style>
	.select {
		width: 180px;
	}
	.quick-list {
		container-type: inline-size;
	}
	.quick {
		display: grid;
		grid-template-columns: 1fr 2fr 1.2fr 1.2fr 28px;
		gap: 8px;
		align-items: end;
		padding: 12px 14px;
	}
	/* Five columns crush each other in a narrow window: two by two, the button after them. */
	@container (max-width: 640px) {
		.quick {
			grid-template-columns: 1fr 1fr;
		}
		.quick .rm {
			justify-self: end;
			grid-column: 2;
		}
	}
	.rm {
		border: 0;
		background: none;
		color: var(--ca-text-secondary);
		height: 30px;
	}
	.custom {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 8px;
		padding: 12px 14px;
	}
	.custom :global(.ca-ta),
	.custom .err,
	.custom > div:last-child {
		grid-column: 1 / -1;
	}
	.err {
		margin: 0;
		font-size: 12px;
		color: var(--ca-semantic-error);
	}
</style>
