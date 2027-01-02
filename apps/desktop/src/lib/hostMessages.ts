/**
 * The catalog side of `#lib/hostText.ts` (and `HostError`, the error a coded rejection becomes: only a rejection that
 * carries a code needs it, and `isHostFailure` recognizes it by name without it): the sentence of each code the terminal host and the Tauri shell send
 * (`code` plus `args`). Loaded on demand (`loadHostMessages`), never at startup: these messages are only needed
 * when a host failure, a host toast or a host status reason is shown.
 *
 * Producers: `crates/atlas-host/src/client.rs` (`CODES`), `crates/atlas-host/src/protocol.rs` (`REPLY_CODES`: a failed
 * `fs_*` or `exec` request), `crates/atlas-host/src/upgrade.rs` (`hostd.older`), `crates/atlas-desktop/src/host.rs`.
 * A code added there is added to the switch below in the same change: `hostText.test.ts` and `hostReplyText.test.ts`
 * render every code of the fixtures those crates write. `m.key` stays static (a switch, never `m[code]`) so messages
 * tree-shake.
 */
import { cloneError } from "#lib/computers/cloneWords.ts";
import type { Wire } from "#lib/hostText.ts";
import { dateTime } from "#lib/i18n/fmt.ts";
import { appLocale } from "#lib/i18n/locale.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import { renderChat } from "#lib/hostChatMessages.ts";
import { scopeWords } from "#lib/crew/join/join.ts";
import { memberAbility, memberRole } from "#lib/crew/people/roleText.ts";

const str = (v: unknown): string | undefined => (typeof v === "string" ? v : undefined);

function feature(cap: string): string {
	switch (cap) {
		case "lsp":
			return m.hostd_wire_feature_lsp();
		case "pty_attach_raw":
			return m.hostd_wire_feature_pty_attach_raw();
		case "agents":
			return m.hostd_wire_feature_agents();
		default:
			return cap;
	}
}

/** A `computer.*` refusal of hostd: the computers of one person. */
function renderComputer(code: string, s: (k: string) => string | undefined): string | undefined {
	const computer = s("computer") ?? "";
	const name = s("name");
	const why = s("why") ?? "";
	switch (code) {
		case "computer.unknown":
			return m.hostd_computer_unknown({ computer });
		case "computer.ambiguous":
			return m.hostd_computer_ambiguous({ computer });
		case "computer.unreachable":
			return name ? m.hostd_computer_unreachable({ name, why }) : m.hostd_computer_no_answer({ why });
		case "computer.removed":
			return m.hostd_computer_removed({ name: name ?? "" });
		case "computer.needs_person":
			return m.hostd_computer_needs_person();
		case "computer.bad_link":
			return m.hostd_computer_bad_link();
		case "computer.bad_code":
			return m.hostd_computer_bad_code();
		case "computer.code_unknown":
			return m.hostd_computer_code_unknown();
		case "computer.offline":
			return m.hostd_computer_offline();
		case "computer.not_confirmed":
			return m.hostd_computer_not_confirmed();
		case "computer.outdated":
			return m.hostd_computer_outdated();
		case "computer.ssh":
			return m.hostd_computer_ssh({ why });
		default:
			return undefined;
	}
}

/** A request hostd refused or could not do: a file, a program, an argument. */
function renderRequest(code: string, s: (k: string) => string | undefined): string | undefined {
	switch (code) {
		case "fs.not_found": {
			const path = s("path");
			return path === undefined ? undefined : m.hostd_wire_fs_not_found({ path });
		}
		case "fs.io": {
			const path = s("path");
			if (path === undefined) return undefined;
			switch (s("kind")) {
				case "permission_denied":
					return m.hostd_wire_fs_permission_denied({ path });
				case "not_a_directory":
					return m.hostd_wire_fs_not_a_directory({ path });
				case "is_a_directory":
					return m.hostd_wire_fs_is_a_directory({ path });
				case "already_exists":
					return m.hostd_wire_fs_already_exists({ path });
				case "other":
					return m.hostd_wire_fs_other({ path });
				default:
					return undefined;
			}
		}
		case "hostd.file_too_large": {
			const file = s("file");
			return file === undefined ? undefined : m.hostd_wire_file_too_large({ file });
		}
		case "exec.spawn_failed": {
			const program = s("program");
			if (program === undefined) return undefined;
			switch (s("reason")) {
				case "not_found":
					return m.hostd_wire_spawn_not_found({ program });
				case "permission_denied":
					return m.hostd_wire_spawn_permission_denied({ program });
				case "other":
					return m.hostd_wire_spawn_other({ program });
				default:
					return undefined;
			}
		}
		case "hostd.invalid_argument":
			switch (s("reason")) {
				case "bad_base64": {
					const field = s("field");
					return field === undefined ? undefined : m.hostd_wire_invalid_base64({ field });
				}
				case "empty":
					return m.hostd_wire_invalid_empty();
				case "no_parent":
					return m.hostd_wire_invalid_no_parent();
				case "invalid": {
					const field = s("field");
					return field === undefined ? undefined : m.hostd_wire_invalid_value({ field });
				}
				default:
					return undefined;
			}
		default:
			return undefined;
	}
}

/** Files a person gives to an agent. */
function renderFile(code: string, args: Record<string, unknown>): string | undefined {
	const s = (k: string) => str(args[k]);
	switch (code) {
		case "pane.crewmate":
			return m.hostd_wire_pane_crewmate();
		case "pane.ended":
			return m.hostd_wire_pane_ended();
		case "crew.attachment.too_big": {
			const name = s("name");
			return name === undefined || typeof args.max_bytes !== "number"
				? undefined
				: m.chat_file_too_big({ name, mb: Math.floor(args.max_bytes / (1024 * 1024)) });
		}
		case "crew.attachment.too_many":
			return typeof args.max === "number" ? m.chat_file_too_many({ count: args.max }) : undefined;
		default:
			return undefined;
	}
}

/** An invite that cannot be used or made. */
function renderInvite(code: string, s: (k: string) => string | undefined): string | undefined {
	switch (code) {
		case "crew.invite.invalid":
			return m.hostd_wire_invite_invalid();
		case "crew.invite.expired":
			return s("owner")
				? m.hostd_wire_invite_expired_owner({ owner: s("owner")! })
				: m.hostd_wire_invite_expired();
		case "crew.invite.used":
			return s("owner") ? m.hostd_wire_invite_used_owner({ owner: s("owner")! }) : m.hostd_wire_invite_used();
		case "crew.invite.revoked":
			return s("owner")
				? m.hostd_wire_invite_revoked_owner({ owner: s("owner")! })
				: m.hostd_wire_invite_revoked();
		case "crew.invite.locked":
			return s("owner")
				? m.hostd_wire_invite_locked_owner({ owner: s("owner")! })
				: m.hostd_wire_invite_locked();
		case "crew.invite.not_found":
			return m.hostd_wire_invite_not_found();
		case "crew.invite.not_pending":
			return m.hostd_wire_invite_not_pending();
		case "crew.invite.github": {
			const login = s("login");
			if (login === undefined) return undefined;
			return s("why") === "unknown"
				? m.hostd_wire_invite_github_unknown({ login })
				: m.hostd_wire_invite_github_unreachable({ login });
		}
		default:
			return undefined;
	}
}

/** A `clone.*` refusal of hostd. */
function renderClone(code: string, s: (k: string) => string | undefined): string | undefined {
	if (code === "clone.forbidden") return m.clone_error_forbidden();
	if (code === "clone.unknown_job") return m.clone_error_unknown_job();
	return cloneError(code, s("path") ?? "", s("detail") ?? "");
}

/** The catalog text of `code`, or `undefined` when the code is unknown or an argument it needs is missing. */
export function render(code: string, args: Record<string, unknown> = {}): string | undefined {
	const s = (k: string) => str(args[k]);
	if (code.startsWith("clone.")) return renderClone(code, s);
	switch (code) {
		case "hostd.older": {
			const version = s("version");
			const app_version = s("app_version");
			if (version === undefined || app_version === undefined) return undefined;
			const missing = Array.isArray(args.missing) ? args.missing.filter((c) => typeof c === "string") : [];
			return missing.length
				? m.hostd_wire_older_features({
						version,
						app_version,
						features: new Intl.ListFormat(appLocale()).format(missing.map(feature)),
					})
				: m.hostd_wire_older({ version, app_version });
		}
		case "hostd.unreachable": {
			const why = s("why");
			return why ? m.hostd_wire_unreachable_why({ why }) : m.hostd_wire_unreachable();
		}
		case "hostd.unanswered":
			return m.errors_host_unanswered();
		case "hostd.request_too_large":
			return m.hostd_wire_request_too_large();
		case "agent.session_missing":
			return m.hostd_wire_agent_session_missing();
		case "agent.session_unreadable":
			return m.hostd_wire_agent_session_unreadable();
		case "pty.input_full":
			return m.hostd_wire_input_full();
		case "agent.busy":
			return m.hostd_wire_agent_busy();
		case "term.agent_refused":
			return m.hostd_wire_term_agent_refused();
		case "mail.refused":
			return m.hostd_wire_mail_refused();
		case "channel.not_found":
			return m.channels_wire_not_found();
		case "channel.bad_name":
			return m.channels_wire_bad_name();
		case "channel.bad_member":
			return m.channels_wire_bad_member();
		case "channel.empty_message":
			return m.channels_wire_message();
		case "channel.limit":
			return m.channels_wire_limit();
		case "channel.store_failed":
			return m.channels_wire_store();
		case "channel.forbidden":
			return m.channels_wire_forbidden();
		case "hostd.updating":
			return m.hostd_wire_updating();
		case "hostd.upgrade_failed": {
			const error = s("error");
			return error === undefined ? undefined : m.hostd_wire_upgrade_failed({ error });
		}
		case "hostd.remote_unreachable": {
			const host = s("host");
			const why = s("why");
			return host === undefined || why === undefined
				? undefined
				: m.hostd_wire_remote_unreachable({ host, why });
		}
		case "hostd.remote_connecting": {
			const host = s("host");
			return host === undefined ? undefined : m.hostd_wire_remote_connecting({ host });
		}
		case "hostd.unknown_command":
			return m.hostd_wire_unknown_command();
		case "hostd.upgraded":
			return m.hostd_wire_upgraded();
		case "hostd.events_dropped":
			return m.hostd_wire_events_dropped();
		case "hostd.closed":
			return m.hostd_wire_closed();
		case "hostd.disconnected":
			return m.hostd_wire_disconnected();
		case "hostd.start_failed":
			return m.hostd_wire_start_failed();
		case "hostd.refused": {
			const why = s("why");
			return why === undefined ? undefined : m.hostd_wire_refused({ why });
		}
		case "hostd.cli_not_found": {
			const command = s("command");
			return command === undefined ? undefined : m.hostd_wire_cli_not_found({ command });
		}
		case "hostd.busy":
			return m.hostd_wire_busy();
		case "hostd.too_many_clients":
			return m.hostd_wire_too_many_clients();
		case "hostd.part_off":
			switch (s("part")) {
				case "chat":
					return m.hostd_notice_chat_off();
				case "crew":
					return m.hostd_notice_crew_off();
				case "phone":
					return m.hostd_notice_phone_off();
				default:
					return m.hostd_wire_part_off();
			}
		case "crew.github_app.exists":
			return m.hostd_wire_github_app_exists();
		case "crew.github_app.code_expired":
			return m.hostd_wire_github_app_code_expired();
		case "crew.github_app.conversion_failed": {
			const status = typeof args.status === "number" ? String(args.status) : undefined;
			return status === undefined ? undefined : m.hostd_wire_github_app_conversion_failed({ status });
		}
		case "crew.github_app.none":
			return m.hostd_wire_github_app_none();
		case "crew.github_app.forbidden":
			return m.hostd_wire_github_app_forbidden();
		case "crew.approval.bypass_disabled":
			return m.hostd_wire_approval_bypass_disabled();
		case "crew.approval.unsupported_engine": {
			const engine = s("engine");
			return engine === undefined ? undefined : m.hostd_wire_approval_unsupported_engine({ engine });
		}
		case "crew.approval.forbidden":
			return m.hostd_wire_approval_forbidden();
		case "crew.approval.stale":
			return m.hostd_wire_approval_stale();
		case "crew.approval.input_unseen":
			return m.hostd_wire_approval_input_unseen();
		case "crew.crewmate.archived":
			return m.hostd_wire_crewmate_archived();
		case "crew.voice.off":
			return m.hostd_wire_voice_off();
		case "crew.voice.not_installed":
			return m.hostd_wire_voice_not_installed();
		case "crew.voice.engine_failed": {
			const engine = s("engine");
			return engine === undefined ? undefined : m.hostd_wire_voice_engine_failed({ engine });
		}
		case "crew.voice.too_long": {
			const max = typeof args.max_seconds === "number" ? String(args.max_seconds) : undefined;
			return max === undefined ? undefined : m.hostd_wire_voice_too_long({ max_seconds: max });
		}
		case "crew.voice.bad_audio":
			return m.hostd_wire_voice_bad_audio();
		case "crew.voice.forbidden":
			return m.hostd_wire_voice_forbidden();
		case "crew.group.not_found":
			return m.hostd_wire_group_not_found();
		case "crew.group.name_taken": {
			const name = s("name");
			return name === undefined ? undefined : m.hostd_wire_group_name_taken({ name });
		}
		case "crew.group.not_empty":
			return m.hostd_wire_group_not_empty();
		case "crew.group.forbidden":
			return m.hostd_wire_group_forbidden();
		case "crew.capability.forbidden":
			return m.hostd_wire_capability_forbidden();
		case "crew.capability.not_found":
			return m.hostd_wire_capability_not_found();
		case "crew.capability.invalid":
			return m.hostd_wire_capability_invalid();
		case "crew.capability.core":
			return m.hostd_wire_capability_core();
		case "crew.capability.limit": {
			const max = typeof args.max === "number" ? String(args.max) : undefined;
			return max === undefined ? undefined : m.hostd_wire_capability_limit({ max });
		}
		case "crew.capability.secret": {
			const name = typeof args.name === "string" ? args.name : undefined;
			return name === undefined ? undefined : m.hostd_wire_capability_secret({ name });
		}
		case "crew.engine_account.key_refused": {
			const engine = s("engine");
			const name = engine === undefined ? undefined : (builtinAgent(engine)?.label ?? engine);
			switch (s("reason")) {
				case "rejected": {
					const status = typeof args.status === "number" ? String(args.status) : undefined;
					return name === undefined || status === undefined
						? undefined
						: m.hostd_account_key_rejected({ engine: name, status });
				}
				case "unreachable":
					return m.hostd_account_key_unreachable();
				case "empty":
					return m.hostd_account_key_empty();
				case "long":
					return m.hostd_account_key_long();
				default:
					return undefined;
			}
		}
		case "crew.engine_account.unsupported": {
			const engine = s("engine");
			const name = engine === undefined ? undefined : (builtinAgent(engine)?.label ?? engine);
			switch (s("reason")) {
				case "engine":
					return name === undefined ? undefined : m.hostd_account_unsupported_engine({ engine: name });
				case "isolated_codex":
					return m.hostd_account_unsupported_isolated_codex();
				default:
					return undefined;
			}
		}
		case "crew.audit.forbidden":
			return m.hostd_wire_audit_forbidden();
		case "crew.audit.key_unavailable":
			return m.hostd_wire_audit_key_unavailable();
		case "crew.group.slots_over_server": {
			const sum = typeof args.sum === "number" ? String(args.sum) : undefined;
			const server = typeof args.server === "number" ? String(args.server) : undefined;
			return sum === undefined || server === undefined
				? undefined
				: m.hostd_wire_group_slots_over_server({ sum, server });
		}
		case "crew.knowledge.not_found":
			return m.hostd_wire_knowledge_not_found();
		case "crew.knowledge.full":
			return m.hostd_wire_knowledge_full();
		case "crew.knowledge.forbidden":
			return m.hostd_wire_knowledge_forbidden();
		case "crew.group.project_outside": {
			const project = s("project");
			return project === undefined ? undefined : m.hostd_wire_group_project_outside({ project });
		}
		case "crew.project.folder_outside": {
			const path = s("path");
			return path === undefined ? undefined : m.hostd_wire_project_folder_outside({ path });
		}
		case "crew.secret.unknown": {
			const name = s("name");
			return name === undefined ? undefined : m.hostd_wire_secret_unknown({ name });
		}
		case "crew.dry_run.invalid": {
			const reason = s("reason");
			return reason === undefined ? undefined : m.hostd_wire_dry_run_invalid({ reason });
		}
		case "crew.replay.newer": {
			const version = typeof args.version === "number" ? String(args.version) : undefined;
			const max = typeof args.max === "number" ? String(args.max) : undefined;
			return version === undefined || max === undefined
				? undefined
				: m.hostd_wire_replay_newer({ version, max });
		}
		case "crew.team.not_found":
			return m.hostd_wire_team_not_found();
		case "crew.team.name_taken": {
			const name = s("name");
			return name === undefined ? undefined : m.hostd_wire_team_name_taken({ name });
		}
		case "crew.team.not_empty":
			return m.hostd_wire_team_not_empty();
		case "crew.org.forbidden":
			return m.hostd_wire_org_forbidden();
		case "crew.org.no_group":
			return m.hostd_wire_org_no_group();
		case "crew.org.cross_group":
			return m.hostd_wire_org_cross_group();
		case "crew.org.self":
			return m.hostd_wire_org_self();
		case "crew.org.cycle":
			return m.hostd_wire_org_cycle();
		case "crew.org.too_deep": {
			const max = typeof args.max === "number" ? String(args.max) : undefined;
			return max === undefined ? undefined : m.hostd_wire_org_too_deep({ max });
		}
		case "crew.org.policy_bound":
			return m.hostd_wire_org_policy_bound();
		case "crew.recruit.engine_failed": {
			const engine = s("engine");
			return engine === undefined ? undefined : m.hostd_wire_recruit_engine_failed({ engine });
		}
		case "crew.recruit.unsupported_engine": {
			const engine = s("engine");
			return engine === undefined ? undefined : m.hostd_wire_recruit_unsupported_engine({ engine });
		}
		case "crew.member.forbidden": {
			if (args.reach === "projects") return m.hostd_wire_member_projects();
			const role = memberRole(s("role"));
			const needs = memberRole(s("needs"));
			const ability = memberAbility(s("ability"));
			return role === undefined || needs === undefined || ability === undefined
				? undefined
				: m.hostd_wire_member_forbidden({ role, needs, ability });
		}
		case "crew.member.unknown":
			return m.hostd_wire_member_unknown();
		case "worktree.locked": {
			const path = s("path");
			const reason = s("reason");
			if (path === undefined || reason === undefined) return undefined;
			if (s("owner")) return m.hostd_wire_worktree_locked_owner({ path, owner: s("owner")!, reason });
			return reason
				? m.hostd_wire_worktree_locked({ path, reason })
				: m.hostd_wire_worktree_locked_bare({ path });
		}
		case "crew.member.not_found":
			return m.hostd_wire_member_not_found();
		case "crew.member.owner_fixed":
			return m.hostd_wire_member_owner_fixed();
		case "crew.card.answered": {
			const name = s("name");
			const at = typeof args.at === "number" ? args.at : undefined;
			if (name === undefined || at === undefined) return undefined;
			return m.hostd_wire_card_answered({
				name,
				time: dateTime(at * 1000, { hour: "2-digit", minute: "2-digit" }),
			});
		}
		case "crew.card.end_user_only": {
			const name = s("name");
			if (name === undefined) return undefined;
			const via = s("via");
			return m.hostd_wire_card_end_user_only({
				who: via === undefined ? name : m.crew_chat_people_author_via({ name, via }),
			});
		}
		case "device.forbidden": {
			// A device paired over iroh asked for what its scopes do not include: the sentence names what is missing.
			const scope = s("scope");
			return scope === undefined ? undefined : m.crew_join_scope_missing({ scope: scopeWords(scope) });
		}
		case "crew.trigger.not_found":
			return m.hostd_wire_trigger_not_found();
		case "crew.trigger.disabled":
			return m.hostd_wire_trigger_disabled();
		case "crew.trigger.held":
			return m.hostd_wire_trigger_held();
		case "crew.trigger.skipped":
			// The reasons a manual start can meet; another one keeps the server's English text.
			switch (s("reason")) {
				case "cooldown":
					return m.hostd_wire_trigger_skipped_cooldown();
				case "rate":
					return m.hostd_wire_trigger_skipped_rate();
				case "already_queued":
					return m.hostd_wire_trigger_skipped_already_queued();
				case "budget":
					return m.hostd_wire_trigger_skipped_budget();
				case "cap":
					return m.hostd_wire_trigger_skipped_cap();
				default:
					return undefined;
			}
		default:
			return (
				renderRequest(code, s) ??
				renderChat(code, s) ??
				renderComputer(code, s) ??
				renderInvite(code, s) ??
				renderFile(code, args)
			);
	}
}

/** A rejected `host_call` that carried a code: its message is already in the app's language. */
export class HostError extends Error {
	readonly code: string;
	readonly args: Record<string, unknown>;
	/**
	 * The failure as machine output (the control socket behind `atlas work done --json`): the stable code and hostd's
	 * English, never the app's language, which is what `message` is in.
	 */
	readonly machine: string;
	constructor(w: Wire) {
		super((w.code && render(w.code, w.args)) || w.message || "");
		this.name = "HostError";
		this.code = w.code ?? "";
		this.args = w.args ?? {};
		this.machine = w.message ? `${this.code}: ${w.message}` : this.code;
	}
}

/** The `HostError` of a coded rejection. */
export const hostError = (w: Wire) => new HostError(w);
