<!--
	SSH hosts a person saved that no computer was added by: kept as they were (test, remove, a project on them), with
	one press to make each a computer.
-->
<script module lang="ts">
	/** The folder typed for a new remote project outlives the settings page. */
	let addPath = $state("");
</script>

<script lang="ts">
	import { onMount } from "svelte";
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { Button, Select, Spinner, StatusChip, toast } from "@codeatlasdev/ui";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { api, errText } from "#lib/api.ts";
	import { dedupeBy } from "#lib/dedupe.ts";
	import { confirmDialog } from "#lib/stores/ask.svelte.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { useHold } from "#lib/settings/hold.ts";
	import Group from "#lib/settings/Group.svelte";
	import LoadError from "#lib/settings/LoadError.svelte";
	import Row from "#lib/settings/Row.svelte";
	import TextInput from "#lib/settings/TextInput.svelte";
	import { sshStatusView } from "#lib/settings/sshStatus.ts";
	import { computers } from "#lib/computers/computers.svelte.ts";
	import { hostsNotAdded } from "#lib/computers/view.ts";
	import { m } from "#lib/i18n/m.ts";

	let { onadd }: { onadd: (alias: string) => void } = $props();

	let saved = $state<string[]>([]);
	let status = $state<Record<string, string>>({});
	let tests = $state<Record<string, string>>({});
	let addHost = $state("");
	let adding = $state(false);

	let loadError = $state<string | null>(null);

	async function load() {
		try {
			const s = await api.settings();
			saved = Array.isArray(s.sshHosts)
				? dedupeBy((s.sshHosts as { alias: string }[]).map((h) => h.alias))
				: [];
			status = await invoke<Record<string, string>>("ssh_status");
			addHost ||= saved[0] ?? "";
			loadError = null;
		} catch (e) {
			loadError = errText(e);
		}
	}

	const hosts = $derived(hostsNotAdded(saved, computers.list));
	$effect(() => {
		if (!hosts.includes(addHost)) addHost = hosts[0] ?? "";
	});

	const hold = useHold();
	onMount(() => {
		hold(load());
		const off = listen<{ alias: string; status: string }>(
			"remote://status",
			(e) => (status[e.payload.alias] = e.payload.status),
		);
		return () => void off.then((u) => u());
	});

	async function test(alias: string) {
		tests[alias] = "…";
		try {
			const r = await invoke<{ home: string; arch: string; os: string; atlas: string | null }>("ssh_test", {
				alias,
			});
			tests[alias] = r.atlas
				? m.settings_agents_ssh_test_result({ system: r.os, arch: r.arch, atlas: r.atlas })
				: m.settings_agents_ssh_test_atlas_missing({ system: r.os, arch: r.arch });
		} catch (e) {
			tests[alias] = errText(e);
		}
	}

	async function remove(alias: string) {
		const names = store.projects.filter((p) => p.host === alias).map((p) => p.name);
		const ok = await confirmDialog(m.settings_agents_ssh_remove_title({ host: alias }), {
			description: names.length
				? m.settings_agents_ssh_remove_body({ names: names.join(", ") })
				: m.settings_agents_ssh_remove_body_empty(),
			confirmLabel: m.common_action_remove(),
			destructive: true,
		});
		if (!ok) return;
		await invoke("ssh_remove", { alias }).catch((e) => toast.error(errText(e)));
		await load();
	}

	async function addProject() {
		if (!addHost || !addPath.trim()) return;
		adding = true;
		try {
			await invoke("projects_add_remote", { alias: addHost, root: addPath.trim() });
			await store.refresh();
			addPath = "";
			marked("added").success(m.settings_agents_ssh_project_added());
		} catch (e) {
			toast.error(errText(e));
		} finally {
			adding = false;
		}
	}
</script>

{#if loadError}
	<LoadError what="ssh" error={loadError} />
{/if}

{#if hosts.length}
	<Group title={m.computers_ssh_title()} description={m.computers_ssh_description()}>
		{#each hosts as h, i (h)}
			{@const view = sshStatusView(status[h])}
			<Row id={i === 0 ? "ssh-hosts" : undefined} label={h} description={tests[h] ?? undefined}>
				<StatusChip status={view.tone} label={view.label} />
				{#if status[h] === "connecting"}<Spinner size={11} />{/if}
				<Button size="sm" variant="outlined" onclick={() => test(h)}>
					{m.crew_settings_engine_section_test_connection()}
				</Button>
				<Button size="sm" onclick={() => onadd(h)}>{m.computers_ssh_add()}</Button>
				<Button size="sm" variant="ghost" onclick={() => remove(h)}>{m.common_action_remove()}</Button>
				{#snippet below()}
					{#if view.detail}<div class="err ca-selectable">
							{view.detail}
						</div>{/if}
				{/snippet}
			</Row>
		{/each}
	</Group>
{/if}

{#if hosts.length}
	<Group
		title={m.settings_agents_ssh_remote_project()}
		description={m.settings_agents_ssh_remote_project_description()}
	>
		<Row
			id="ssh-project"
			label={m.settings_agents_ssh_host()}
			description={m.settings_agents_ssh_host_description()}
		>
			<div class="select">
				<Select
					size="sm"
					value={addHost}
					options={hosts.map((h) => ({ value: h, label: h }))}
					onchange={(v) => (addHost = v)}
				/>
			</div>
		</Row>
		<Row
			label={m.settings_agents_ssh_project_folder()}
			description={m.settings_agents_ssh_project_folder_description()}
			stack
		>
			<!-- i18n-ignore: an example path, not prose -->
			<TextInput
				mono
				width="100%"
				label={m.settings_agents_ssh_project_folder()}
				placeholder="/home/you/project"
				value={addPath}
				oninput={(v) => (addPath = v)}
				onchange={(v) => (addPath = v)}
			/>
		</Row>
		<Row
			label={m.settings_agents_ssh_add_project_label()}
			description={m.settings_agents_ssh_add_project_description()}
		>
			<Button size="sm" disabled={adding || !addPath.trim()} onclick={addProject}>
				{m.settings_agents_ssh_add_project()}
			</Button>
		</Row>
	</Group>
{/if}

<style>
	.select {
		width: 180px;
	}
	.err {
		font-size: 11.5px;
		color: var(--ca-semantic-error, #d33);
		white-space: pre-wrap;
	}
</style>
