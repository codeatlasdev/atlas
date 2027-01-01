/// Atlas Crew protocol models (hostd `crewmate_*` payloads): the crewmate list entry and
/// what it carries (approval, waiting/running task, last result), and the pairing invite
/// pushed by a crew server. Plain Dart, no codegen.
library;

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// Pending approval on a crewmate (from crewmate_list pending_approval field).
/// One condition of a policy rule that did not hold (`agent_approval.rule.conditions[].failed[]`).
class FailedCondition {
  const FailedCondition({
    required this.condition,
    required this.code,
    required this.args,
    required this.why,
  });
  final String condition;

  /// A stable id of why (`label_missing`, `review_on_old_head`...); null from a hostd that predates codes.
  final String? code;
  final Map<String, dynamic> args;
  final String why;
}

class CrewmatePendingApproval {
  final String req;
  final String? toolName;

  /// Null when the event left the input out because it was too large ([inputOmitted] says so, and `agent_approval_input` reads
  /// it).
  final dynamic toolInput;
  final String paneKey;

  /// hostd's own word that the input was left out (never the shape of [toolInput]): its size and digest.
  final ApprovalInputOmitted? inputOmitted;

  /// Set when a rail forced the question (protected path, a task that never auto-runs): no mode removes it, and
  /// "Allow for this task" does not apply to it.
  final ApprovalRail? rail;

  /// What an answer is bound to: the call as it was held. Sent back with the answer (`agent_approve`).
  final String? actionHash;

  /// The policy rule that held the call, and whether it is a call a restart interrupted, asked again.
  final String? ruleId;

  /// That rule's name and reason as hostd words them (English for a shipped one; `ruleWords` translates those).
  final String? ruleLabel;
  final String? ruleReason;

  /// The conditions of that rule (a merge that waits on evidence) that did not hold: the card words each from its `code`
  /// and `args` in the phone's language; `why` is hostd's English sentence, for the audit, never shown.
  final List<FailedCondition> failedConditions;
  final bool reaskedAfterRestart;

  /// The run ended at this call and nothing runs while it waits: the task continues when it is answered. `expiresAt` is
  /// when an unanswered call ends the task (unix seconds), null from a server before durable approvals.
  final bool suspended;
  final int? expiresAt;

  const CrewmatePendingApproval({
    required this.req,
    this.toolName,
    this.toolInput,
    required this.paneKey,
    this.inputOmitted,
    this.rail,
    this.actionHash,
    this.ruleId,
    this.ruleLabel,
    this.ruleReason,
    this.failedConditions = const [],
    this.reaskedAfterRestart = false,
    this.suspended = false,
    this.expiresAt,
  });

  /// The task the question belongs to: the last part of `crew:<crewmate>:<task>`, null for another shape.
  String? get taskId {
    final parts = paneKey.split(':');
    return parts.length >= 3 ? parts[2] : null;
  }

  factory CrewmatePendingApproval.fromJson(Map<String, dynamic> j) =>
      CrewmatePendingApproval(
        req: j['req'] as String? ?? '',
        toolName: j['tool_name'] as String?,
        toolInput: j['tool_input'],
        paneKey: j['pane_key'] as String? ?? '',
        inputOmitted: ApprovalInputOmitted.tryParse(j['tool_input_omitted']),
        rail: ApprovalRail.tryParse(j['rail']),
        actionHash: j['action_hash'] as String?,
        ruleId: (j['rule'] as Map?)?['id'] as String?,
        ruleLabel: (j['rule'] as Map?)?['label'] as String?,
        ruleReason: (j['rule'] as Map?)?['reason'] as String?,
        failedConditions: [
          for (final c in ((j['rule'] as Map?)?['conditions'] as List? ?? []))
            for (final f in ((c as Map?)?['failed'] as List? ?? []))
              FailedCondition(
                condition: (f as Map)['condition'] as String? ?? '',
                code: f['code'] as String?,
                args: ((f['args'] as Map?) ?? const {}).cast<String, dynamic>(),
                why: f['why'] as String? ?? '',
              ),
        ],
        reaskedAfterRestart: j['reasked_after_restart'] == true,
        suspended: j['suspended'] == true,
        expiresAt: (j['expires_at'] as num?)?.toInt(),
      );
}

/// A task parked on a card (`crewmate_list.waiting_task`): the card and the captures the agent took, as records.
class CrewmateWaitingTask {
  const CrewmateWaitingTask({
    required this.id,
    required this.action,
    this.result,
    this.attachments = const [],
  });
  final String id;
  final TaskAction action;

  /// What the agent said before the card.
  final String? result;
  final List<TaskAttachment> attachments;

  /// Kinds that offer Retry / Override: the list card can answer them without opening the chat.
  bool get retryable => action.kind == 'refused' || action.kind == 'prove_ui';

  factory CrewmateWaitingTask.fromJson(Map<String, dynamic> j) =>
      CrewmateWaitingTask(
        id: j['id'] as String? ?? '',
        action: TaskAction.fromJson(
          (j['action'] as Map).cast<String, dynamic>(),
        ),
        result: j['result'] as String?,
        attachments: [
          for (final a in (j['attachments'] as List<dynamic>?) ?? const [])
            TaskAttachment.fromJson((a as Map).cast<String, dynamic>()),
        ],
      );
}

class CrewmateStep {
  const CrewmateStep({required this.ts, required this.text, this.group});
  final int ts;
  final String text;

  /// Agent title grouping this step ("CART: Testar store api e carrinho").
  final String? group;
  factory CrewmateStep.fromJson(Map<String, dynamic> j) => CrewmateStep(
    ts: (j['ts'] as num?)?.toInt() ?? 0,
    text: j['text'] as String? ?? '',
    group: j['group'] as String?,
  );
}

class CrewmateLast {
  const CrewmateLast({
    required this.text,
    required this.state,
    required this.ts,
  });
  final String text;
  final String state;
  final int ts;
  factory CrewmateLast.fromJson(Map<String, dynamic> j) => CrewmateLast(
    text: j['text'] as String? ?? '',
    state: j['state'] as String? ?? '',
    ts: (j['ts'] as num?)?.toInt() ?? 0,
  );
}

/// Running task reference from crewmate_list: {id, pane} object.
/// The real producer (crew/mod.rs crewmate_list) emits this as an object,
/// never a bare string.
class CrewmateRunningTask {
  const CrewmateRunningTask({required this.id, required this.pane});
  final String id;
  final String pane;
  factory CrewmateRunningTask.fromJson(Map<String, dynamic> j) =>
      CrewmateRunningTask(
        id: j['id'] as String? ?? '',
        pane: j['pane'] as String? ?? '',
      );
}

/// What the phone can do to a crewmate's status (`crewmate_pause`, `crewmate_resume`, `crewmate_archive`, `Act`
/// scope). Resume is "Restore" in the words of an archived crewmate.
enum CrewmateStatusAction {
  pause('crewmate_pause'),
  resume('crewmate_resume'),
  archive('crewmate_archive');

  const CrewmateStatusAction(this.command);
  final String command;
}

/// The `info.caps` entry of a crew server that binds an answer to the call it was given for (`agent_approve
/// {action_hash}`) and keeps approval records (#688). An older one would drop the hash without a word.
const approvalRecordsCap = 'approval_records';

/// The `info.caps` entry of a crew server that knows crewmate statuses and their commands.
const crewmateStatusCap = 'crewmate_status';

/// The `info.caps` entry of a crew server that can pause a group (`group_pause`, `group_resume`).
const groupStatusCap = 'group_status';

/// The `info.caps` entry of a crew server whose groups carry instructions, secrets and defaults (#805).
const groupConfigCap = 'group_config';

/// The `info.caps` entry of a crew server with CPU, disk and heavy-job limits (`crew_resources`, #710).
const resourcesCap = 'crew_resources';

/// The server has secrets as leases (`crewmate_secrets`, `crew_secret_revoke`, #705).
const secretsCap = 'crew_secrets';

/// The capability a crew server reports when crewmates have budgets (`budget` and `over_budget` on a listed crewmate, the
/// `budget` card, `crewmate_budget_raise`, #692).
const crewBudgetCap = 'crew_budget';

/// What a crewmate may spend and used today (`crewmate_list.budget`).
class CrewmateBudget {
  const CrewmateBudget({
    required this.day,
    required this.limits,
    required this.over,
    required this.usdReported,
    required this.usedTokens,
    required this.usedUsd,
    required this.usedTasks,
  });

  /// The budget day, `YYYY-MM-DD` on the clock of the crew's budget time zone.
  final String day;

  /// The limits that bind it (`tokens_per_day`, `usd_per_day`, `wall_minutes_per_task`, `tasks_per_day`, `tz`).
  final Map<String, dynamic> limits;

  /// The daily limits that are used up.
  final List<String> over;

  /// Whether its engine records a cost in US dollars: without one `usd_per_day` never stops it.
  final bool usdReported;
  final int usedTokens;
  final double usedUsd;
  final int usedTasks;

  /// A dollar limit that can never stop this crewmate.
  bool get usdLimitIsInert => limits['usd_per_day'] != null && !usdReported;

  factory CrewmateBudget.fromJson(Map<String, dynamic> j) {
    final used = (j['used'] as Map?)?.cast<String, dynamic>() ?? const {};
    return CrewmateBudget(
      day: j['day'] as String? ?? '',
      limits: (j['limits'] as Map?)?.cast<String, dynamic>() ?? const {},
      over: [for (final o in (j['over'] as List?) ?? const []) o as String],
      usdReported: j['usd_reported'] as bool? ?? false,
      usedTokens: (used['tokens'] as num?)?.toInt() ?? 0,
      usedUsd: (used['usd'] as num?)?.toDouble() ?? 0,
      usedTasks: (used['tasks'] as num?)?.toInt() ?? 0,
    );
  }
}

/// The capability a crew server reports when an automation can carry limits (`cooldown_s`, ...) and routines are
/// schedule automations (#690).
const startGateCap = 'start_gate';

/// The capability a crew server reports when a crewmate and its automations take `session: fresh | continue` (#1063).
const crewSessionCap = 'crew_session';

/// The capability a crew server reports when it also takes `session: per_subject`: one conversation per GitHub issue or
/// pull request (#1323). A server without it refuses the word.
const crewSessionSubjectCap = 'crew_session_subject';

class CrewmateEntry {
  const CrewmateEntry({
    required this.id,
    required this.name,
    required this.role,
    required this.agent,
    required this.mode,
    required this.state,
    this.status = 'active',
    this.approvalSupported = true,
    this.unattendedEngine = false,
    this.engineUnsealed = false,
    this.engineMcpNotExclusive = false,
    this.hookTaskUnbound = false,
    this.engineKind,
    this.engineAccounts,
    this.overBudget = false,
    this.budget,
    this.runningTask,
    this.queued = 0,
    this.last,
    this.pendingApproval,
    this.waitingTask,
    this.triggers = const [],
    this.routines = const [],
    this.shortReplies,
    this.spokenReplies = false,
    this.look,
    this.group,
    this.firstMate = false,
    this.containers = false,
    this.memoryBytes,
    this.memoryOver = false,
    this.org,
    this.fromChat = false,
  });
  final String id;
  final String name;
  final String role;

  /// It was made from a chat and knows that conversation (`from_chat`; absent on an older server).
  final bool fromChat;

  /// Whether the owner turned containers on for it (`limits.containers`, cap `crew_containers`): its own rootless Docker.
  final bool containers;

  /// How big its `memory.md` is (`memory.bytes`, #1066); null from a server that does not say. [memoryOver]: past the
  /// cap the server keeps it under (`memory.over`), when the oldest notes go to an archive.
  final int? memoryBytes;
  final bool memoryOver;

  /// The crewmate's look as the crew server stores it (`look` in crewmate_list), untrusted:
  /// `CrewLook.from` keeps each valid field and falls back per field.
  final Map<String, dynamic>? look;

  /// The crew group it is in (#804); null for the default group and on a crew server before groups.
  final String? group;

  /// It takes what names no crewmate in its group (#1259, `first_mate` in crewmate_list): true on one crewmate per group
  /// and on one of those in no group; false from a server before the first mate.
  final bool firstMate;

  /// Its team, manager and charter (#698); null while it has none, and on a crew server before teams.
  final CrewmateOrg? org;
  final String agent;

  /// What it may run without asking. Changes with `crewmate_set_approval`; every client sees it live.
  final PermissionMode mode;
  final String
  state; // idle | working | needs_you, or a state a newer crew server added

  /// False for a state this build does not know ("Update Atlas to see this"); it is shown as idle otherwise.
  bool get stateKnown => const {'idle', 'working', 'needs_you'}.contains(state);

  /// `active` | `paused` | `archived`, or a status a newer crew server added. Separate from [state] (what it is
  /// doing now) and from the crew-wide kill switch (`crewmate_list.paused`). An older server sends none: active.
  final String status;

  /// False for a status this build does not know: no badge, no actions ("Update Atlas to see this" where there is room).
  bool get statusKnown =>
      const {'active', 'paused', 'archived'}.contains(status);
  bool get isPaused => status == 'paused';
  bool get isArchived => status == 'archived';

  /// What the crewmate's menu offers now: pause or archive an active one, resume or archive a paused one, restore
  /// (resume) an archived one, nothing for a status this build does not know.
  List<CrewmateStatusAction> get statusActions => switch (status) {
    'active' => const [
      CrewmateStatusAction.pause,
      CrewmateStatusAction.archive,
    ],
    'paused' => const [
      CrewmateStatusAction.resume,
      CrewmateStatusAction.archive,
    ],
    'archived' => const [CrewmateStatusAction.resume],
    _ => const [],
  };

  /// False for an engine with no approval channel (codex, opencode): it always runs unattended, `mode` is Bypass and
  /// cannot change.
  final bool approvalSupported;

  /// Its engine cannot ask and the crew lets tasks that are not the owner's run on it anyway
  /// (`allow_unattended_engines`): a warning is shown.
  final bool unattendedEngine;

  /// Its engine does not run in a configuration directory hostd owns (the root helper is older than hostd): tasks that are not the owner's
  /// wait for the opt-in. A warning is shown.
  final bool engineUnsealed;

  /// The server's omp cannot be told to load only the Atlas MCP server (older than 19.4.3): a warning is shown.
  final bool engineMcpNotExclusive;

  /// Its hook calls are tied to a task only by a token that ends with the task (it does not run as its own Linux user).
  final bool hookTaskUnbound;

  /// `engine.kind` (`agui`: a remote AG-UI agent runs its tasks); null for a crewmate with no engine config.
  final String? engineKind;

  /// `engine.accounts`: the engine accounts it runs on, in the order it tries them (#1266); `null` when it uses every
  /// account of the server.
  final List<String>? engineAccounts;

  /// A daily limit of its budget is used up: new tasks wait on a card (#692).
  final bool overBudget;

  /// Its budget and what it used today; null while nothing limits it.
  final CrewmateBudget? budget;
  final CrewmateRunningTask? runningTask;
  final int queued;
  final CrewmateLast? last;
  final CrewmatePendingApproval? pendingApproval;

  /// A task parked on a card (refused, unproven UI, a question): shown in the crew list's "Captain's call".
  final CrewmateWaitingTask? waitingTask;
  final List<Trigger> triggers;

  /// Cron routines (`crewmate_list.routines`); `crewmate_routine_set` replaces the whole list.
  final List<Routine> routines;
  final bool? shortReplies;

  /// hostd asks this crewmate's agent to end each reply with a short line for listening (`spoken_replies`).
  final bool spokenReplies;
  factory CrewmateEntry.fromJson(Map<String, dynamic> j) => CrewmateEntry(
    id: j['id'] as String? ?? '',
    name: j['name'] as String? ?? '',
    role: j['role'] as String? ?? '',
    agent: j['agent'] as String? ?? '',
    mode: PermissionMode.ofEntry(j),
    state: j['state'] as String? ?? 'idle',
    status: j['status'] as String? ?? 'active',
    approvalSupported: j['approval_supported'] as bool? ?? true,
    unattendedEngine: j['unattended_engine'] as bool? ?? false,
    engineUnsealed: j['engine_unsealed'] as bool? ?? false,
    engineMcpNotExclusive: j['engine_mcp_not_exclusive'] as bool? ?? false,
    hookTaskUnbound: j['hook_task_unbound'] as bool? ?? false,
    engineKind: (j['engine'] as Map?)?['kind'] as String?,
    engineAccounts: ((j['engine'] as Map?)?['accounts'] as List?)
        ?.cast<String>(),
    overBudget: j['over_budget'] as bool? ?? false,
    containers: (j['limits'] as Map?)?['containers'] == true,
    memoryBytes: ((j['memory'] as Map?)?['bytes'] as num?)?.toInt(),
    memoryOver: (j['memory'] as Map?)?['over'] == true,
    budget: j['budget'] == null
        ? null
        : CrewmateBudget.fromJson((j['budget'] as Map).cast<String, dynamic>()),
    runningTask: j['running_task'] == null
        ? null
        : CrewmateRunningTask.fromJson((j['running_task'] as Map).cast()),
    queued: (j['queued'] as num?)?.toInt() ?? 0,
    last: j['last'] == null
        ? null
        : CrewmateLast.fromJson((j['last'] as Map).cast()),
    pendingApproval: j['pending_approval'] == null
        ? null
        : CrewmatePendingApproval.fromJson(
            (j['pending_approval'] as Map).cast(),
          ),
    waitingTask: j['waiting_task'] == null
        ? null
        : CrewmateWaitingTask.fromJson((j['waiting_task'] as Map).cast()),
    triggers: [
      for (final t in (j['triggers'] as List<dynamic>?) ?? const [])
        Trigger.fromJson((t as Map).cast()),
    ],
    routines: [
      for (final r in (j['routines'] as List<dynamic>?) ?? const [])
        Routine.fromJson((r as Map).cast()),
    ],
    shortReplies: j['short_replies'] as bool?,
    spokenReplies: j['spoken_replies'] == true,
    look: (j['look'] as Map?)?.cast<String, dynamic>(),
    group: j['group'] as String?,
    firstMate: j['first_mate'] == true,
    org: CrewmateOrg.tryParse(j['org']),
    fromChat: j['from_chat'] != null && j['from_chat'] != false,
  );
}

class ComputerInvite {
  const ComputerInvite({required this.url, required this.name});
  final String url;
  final String name;
}
