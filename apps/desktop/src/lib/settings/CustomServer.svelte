<script lang="ts">
	import { Button, TextArea, TextField } from "@codeatlasdev/ui";
	import type { LspLanguagePref } from "#lib/prefs.ts";
	import { formatArgs, parseArgs } from "./args.ts";
	import { commandProblem, hasCustom, jsonText, parseJsonObject } from "./languages.ts";
	import { m } from "#lib/i18n/m.ts";

	/**
	 * Custom server of one language: command, arguments and the two JSON blobs the server gets.
	 * Text boxes commit on change; invalid text shows its error and the last valid value stays saved.
	 */
	let {
		language,
		label,
		pref,
		onsave,
		onreset,
	}: {
		language: string;
		/** Human name of the language, for labels. */
		label: string;
		pref: LspLanguagePref | undefined;
		onsave: (patch: Partial<LspLanguagePref>) => void;
		onreset: () => void;
	} = $props();

	let command = $derived(pref?.command ?? "");
	let argsText = $derived(formatArgs(pref?.args ?? []));
	let initText = $derived(jsonText(pref?.initialization_options));
	let settingsText = $derived(jsonText(pref?.settings));

	/** What the user typed in a box that did not parse; cleared on the next valid commit. */
	let argsError = $state("");
	let initError = $state("");
	let settingsError = $state("");
	/** The text currently in the box, so an invalid entry stays visible while it is wrong. */
	let initDraft = $state<string | null>(null);
	let settingsDraft = $state<string | null>(null);
	let argsDraft = $state<string | null>(null);

	let cmdProblem = $derived(commandProblem(command));

	function commitCommand(text: string) {
		const t = text.trim();
		onsave({ command: t === "" ? undefined : t });
	}

	function commitArgs(text: string) {
		const r = parseArgs(text);
		if (!r.ok) {
			argsError = r.error;
			argsDraft = text;
			return;
		}
		argsError = "";
		argsDraft = null;
		onsave({ args: r.args.length === 0 ? undefined : r.args });
	}

	function commitJson(
		key: "initialization_options" | "settings",
		text: string,
		setError: (e: string) => void,
		setDraft: (d: string | null) => void,
	) {
		const r = parseJsonObject(text);
		if (!r.ok) {
			setError(r.error);
			setDraft(text);
			return;
		}
		setError("");
		setDraft(null);
		onsave({ [key]: r.value });
	}

	function reset() {
		argsError = initError = settingsError = "";
		argsDraft = initDraft = settingsDraft = null;
		onreset();
	}
</script>

<div class="custom">
	<TextField
		class="mono-value"
		size="sm"
		label={m.settings_agents_agent_command()}
		aria-label={m.settings_editor_custom_command_aria({ language: label })}
		placeholder={m.settings_editor_custom_command_placeholder()}
		spellcheck="false"
		value={command}
		description={m.settings_editor_custom_command_help()}
		error={cmdProblem ?? undefined}
		onchange={commitCommand}
	/>

	<!-- i18n-ignore: an example flag, not prose -->
	<TextField
		class="mono-value"
		size="sm"
		label={m.settings_editor_custom_args()}
		aria-label={m.settings_editor_custom_args_aria({ language: label })}
		placeholder="--stdio"
		spellcheck="false"
		value={argsDraft ?? argsText}
		description={m.settings_editor_custom_args_help()}
		error={argsError || undefined}
		oninput={(v) => (argsDraft = v)}
		onchange={commitArgs}
	/>

	<TextArea
		class="mono-value"
		label={m.settings_editor_custom_init()}
		aria-label={m.settings_editor_custom_init_aria({ language: label })}
		rows={4}
		spellcheck="false"
		placeholder={'{ "preferences": { "importModuleSpecifier": "relative" } }'}
		value={initDraft ?? initText}
		description={m.settings_editor_custom_init_help()}
		error={initError ? m.settings_editor_custom_last_valid_kept({ error: initError }) : undefined}
		oninput={(v) => (initDraft = v)}
		onchange={(v) =>
			commitJson(
				"initialization_options",
				v,
				(msg) => (initError = msg),
				(d) => (initDraft = d),
			)}
	/>

	<TextArea
		class="mono-value"
		label={m.settings_editor_custom_settings()}
		aria-label={m.settings_editor_custom_settings_aria({ language: label })}
		rows={4}
		spellcheck="false"
		placeholder={'{ "gopls": { "staticcheck": true } }'}
		value={settingsDraft ?? settingsText}
		description={m.settings_editor_custom_settings_help()}
		error={settingsError ? m.settings_editor_custom_last_valid_kept({ error: settingsError }) : undefined}
		oninput={(v) => (settingsDraft = v)}
		onchange={(v) =>
			commitJson(
				"settings",
				v,
				(msg) => (settingsError = msg),
				(d) => (settingsDraft = d),
			)}
	/>

	<div class="actions">
		<Button
			size="sm"
			variant="outlined"
			disabled={!hasCustom(pref) && !argsDraft && !initDraft && !settingsDraft}
			onclick={reset}
		>
			{m.settings_editor_custom_reset()}
		</Button>
		<span class="note">{m.settings_editor_custom_apply_note()}</span>
	</div>
</div>

<style>
	.custom {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.note {
		font-size: 11.5px;
		color: var(--ca-text-hint);
	}
</style>
