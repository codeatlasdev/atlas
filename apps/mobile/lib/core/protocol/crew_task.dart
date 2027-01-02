/// A crewmate task and what hangs off it: the blocking action, attachments, GitHub origin.
library;

import 'package:atlas_mobile/core/protocol/ask_request.dart';
import 'package:atlas_mobile/core/protocol/crew_author.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/l10n.dart' show AppLocalizations;

/// A crew action that blocks a task, sent when state is `waiting_action`.
class TaskAction {
  const TaskAction({required this.kind, required this.data});
  final String kind;
  final Map<String, dynamic> data;

  /// The kinds this build has a card for; any other is one a newer crew server added ("Update Atlas to see this").
  static const knownKinds = {
    'connect_github',
    'provide_secret',
    'input',
    'choose',
    'sign_in_engine',
    'add_trigger',
    'refused',
    'prove_ui',
    'uncertain_call',
    'unattended_engine',
    'dropped',
    'budget',
    'engine_limit',
    'delegation',
    'approval',
  };

  bool get known => knownKinds.contains(kind);

  String? get reason => data['reason'] as String?;
  String? get name => data['name'] as String?;
  String? get label => data['label'] as String?;
  String? get placeholder => data['placeholder'] as String?;
  String? get question => data['question'] as String?;
  List<String> get options =>
      (data['options'] as List?)?.cast<String>() ?? const [];
  String? get engine => data['engine'] as String?;

  /// For `dropped` actions: the queue cap that was reached and how many automatic starts were dropped.
  int get cap => (data['cap'] as num?)?.toInt() ?? 0;
  int get dropped => (data['dropped'] as num?)?.toInt() ?? 0;

  /// For `budget` actions: the daily limit that is used up (`tokens_per_day`, `usd_per_day`, `tasks_per_day`), what is
  /// used and what it allows today, in that limit's unit (tokens, US dollars, tasks).
  String get limit => data['limit'] as String? ?? '';
  double get used => (data['used'] as num?)?.toDouble() ?? 0;
  double get max => (data['max'] as num?)?.toDouble() ?? 0;

  /// For `engine_limit` actions (#1266, every engine account the crewmate may use is at its plan limit): the earliest return
  /// (unix seconds) and each account with its own, `label` empty for the default sign-in.
  int get limitUntil => (data['until'] as num?)?.toInt() ?? 0;
  List<({String name, int until})> get limitedAccounts => [
    for (final a in (data['accounts'] as List?) ?? const [])
      if (a is Map)
        (
          name: (a['label'] as String?) ?? '',
          until: (a['until'] as num?)?.toInt() ?? 0,
        ),
  ];

  /// For `delegation` actions: the crewmate that asked (its id and the name it had), and what it wrote: agent text, shown
  /// as quoted data and never as an instruction.
  String get fromCrewmate => data['from_crewmate'] as String? ?? '';
  String get fromName => data['from_name'] as String? ?? '';
  String get objective => data['objective'] as String? ?? '';

  /// The start of the context it gave (cut at 2000 characters), its whole length, and the paths it named: more agent
  /// text, shown as data.
  String get delegationContext => data['context'] as String? ?? '';
  int get delegationContextChars =>
      (data['context_chars'] as num?)?.toInt() ?? 0;
  List<String> get delegationPaths =>
      (data['paths'] as List?)?.cast<String>() ?? const [];

  /// For `approval` actions (a tool call held for the owner, nothing running): the tool and when it expires (unix seconds).
  String get approvalTool => data['tool'] as String? ?? '';
  int get approvalExpiresAt => (data['expires_at'] as num?)?.toInt() ?? 0;

  /// For `refused` actions: why Atlas's guards refused the work.
  List<String> get reasons =>
      (data['reasons'] as List?)?.cast<String>() ?? const [];

  /// For `uncertain_call` actions: the command of each call a restart cut short (one line each).
  List<String> get uncertainCalls => [
    for (final c in (data['calls'] as List?) ?? const [])
      ((c as Map)['summary'] as String?)?.trim().isNotEmpty == true
          ? c['summary'] as String
          : (c['tool'] as String? ?? ''),
  ];

  /// For `add_trigger` actions: the proposed trigger kind.
  TriggerKind? get triggerKind {
    if (kind != 'add_trigger') return null;
    final t = data['trigger'];
    if (t == null) return null;
    return TriggerKind.fromJson((t as Map).cast<String, dynamic>());
  }

  /// For `add_trigger` actions: the proposed prompt text.
  String? get triggerPrompt =>
      kind == 'add_trigger' ? data['prompt'] as String? : null;

  factory TaskAction.fromJson(Map<String, dynamic> j) =>
      TaskAction(kind: j['kind'] as String? ?? '', data: j);
}

/// An image kept with a task (hostd `Attachment`). Never carries the bytes.
class TaskAttachment {
  final String name;
  final String mime;
  final int bytesLen;
  final String sha256;

  /// Where the agent finds it, relative to its work dir.
  final String path;

  /// `agent` for a capture the crewmate took; empty for an image the owner sent.
  final String source;

  const TaskAttachment({
    required this.name,
    required this.mime,
    required this.bytesLen,
    required this.sha256,
    required this.path,
    this.source = '',
  });

  /// A capture the crewmate took (what the cards show), not an image the owner sent.
  bool get fromAgent => source == 'agent';

  factory TaskAttachment.fromJson(Map<String, dynamic> j) => TaskAttachment(
    name: j['name'] as String? ?? '',
    mime: j['mime'] as String? ?? '',
    bytesLen: (j['bytes_len'] as num?)?.toInt() ?? 0,
    sha256: j['sha256'] as String? ?? '',
    path: j['path'] as String? ?? '',
    source: j['source'] as String? ?? '',
  );
}

/// The engine account that carried the task (`run.account`), only on a server with several for its engine: its label,
/// empty for the default sign-in. `null` when the task names none.
String? _ranOn(Map<String, dynamic> j) {
  final a = (j['run'] as Map?)?['account'] as Map?;
  return a == null ? null : (a['label'] as String? ?? '');
}

Map? _runBudget(Map<String, dynamic> j) =>
    (j['run'] as Map?)?['budget'] as Map?;

/// The crewmate that delegated the task (`run.parent`), only for a task a delegation made.
String? _delegatedFrom(Map<String, dynamic> j) {
  if (j['source'] != 'delegation') return null;
  final parent = (j['run'] as Map?)?['parent'] as Map?;
  return parent?['crewmate'] as String?;
}

/// The task a task waits for because it delegated with `wait` (`run.waiting_on`, kind `child`).
String? _waitingOnChild(Map<String, dynamic> j) {
  final w = (j['run'] as Map?)?['waiting_on'] as Map?;
  return w?['kind'] == 'child' ? w!['ref'] as String? : null;
}

/// One file of a task's review: the lines it added and removed since the base the work is measured against.
class ReviewFile {
  const ReviewFile({
    required this.path,
    required this.additions,
    required this.deletions,
  });
  final String path;
  final int additions;
  final int deletions;

  factory ReviewFile.fromJson(Map<String, dynamic> j) => ReviewFile(
    path: j['path'] as String? ?? '',
    additions: (j['additions'] as num?)?.toInt() ?? 0,
    deletions: (j['deletions'] as num?)?.toInt() ?? 0,
  );
}

/// What a person looks at before trusting a finished task (hostd `Review`, built when the task ends).
class TaskReview {
  const TaskReview({
    this.branch,
    this.prUrl,
    this.files = const [],
    this.filesTotal = 0,
    this.additions = 0,
    this.deletions = 0,
    this.gateCommand,
    this.gateRan = true,
    this.gateExitCode,
    this.gateRunning = false,
    this.gateError,
    this.captures = 0,
    this.profileStatus,
    this.profileFields = const [],
  });

  final String? branch;

  /// The pull request the task opened.
  final String? prUrl;

  /// Most changed first, at most 100; [filesTotal] counts them all.
  final List<ReviewFile> files;
  final int filesTotal;
  final int additions;
  final int deletions;

  /// The profile's gate: its command, whether the agent ran it (through the server's heavy queue) and its exit code
  /// (null when a signal ended it, or it did not run). No command: the profile has no gate.
  final String? gateCommand;
  final bool gateRan;
  final int? gateExitCode;

  /// The task ended while the gate went on (`gate.running`): the server fills the result in when it ends.
  final bool gateRunning;

  /// Why the run has no verdict of its own (`gate.error`): it ran out of memory, it was cancelled.
  final String? gateError;

  /// How many images the agent captured.
  final int captures;

  /// `added`, `changed` or `deleted` when the task changed `.atlas/crew.yaml`; null otherwise.
  final String? profileStatus;
  final List<String> profileFields;

  bool get hasGate => gateCommand != null;
  bool get gatePassed =>
      hasGate &&
      gateRan &&
      !gateRunning &&
      gateError == null &&
      gateExitCode == 0;

  /// Files the list leaves out.
  int get hiddenFiles => (filesTotal - files.length).clamp(0, filesTotal);

  factory TaskReview.fromJson(Map<String, dynamic> j) {
    final gate = (j['gate'] as Map?)?.cast<String, dynamic>();
    final profile = (j['profile'] as Map?)?.cast<String, dynamic>();
    return TaskReview(
      branch: j['branch'] as String?,
      prUrl: j['pr_url'] as String?,
      files: [
        for (final f in (j['files'] as List<dynamic>?) ?? const [])
          ReviewFile.fromJson((f as Map).cast<String, dynamic>()),
      ],
      filesTotal: (j['files_total'] as num?)?.toInt() ?? 0,
      additions: (j['additions'] as num?)?.toInt() ?? 0,
      deletions: (j['deletions'] as num?)?.toInt() ?? 0,
      gateCommand: gate?['command'] as String?,
      gateRan: gate?['ran'] as bool? ?? true,
      gateExitCode: (gate?['exit_code'] as num?)?.toInt(),
      gateRunning: gate?['running'] as bool? ?? false,
      gateError: gate?['error'] as String?,
      captures: ((j['captures'] as List<dynamic>?) ?? const []).length,
      profileStatus: profile?['status'] as String?,
      profileFields: [
        for (final f in (profile?['fields'] as List<dynamic>?) ?? const [])
          '$f',
      ],
    );
  }
}

/// A task enqueued or completed on a crewmate.
class CrewmateTask {
  final String id;
  final int ts;
  final String source;
  final String prompt;
  final String state; // queued|running|done|failed|cancelled|waiting_action
  final String? pane;
  final String? result;
  final String? error;

  /// The stable name of [error] when hostd ended the task itself (`crew.budget.wall_time`, `crew.budget.stopped`): the
  /// app words it in its own language ([taskErrorText]).
  final String? errorCode;

  /// The wall-time limit the task ran under (`run.budget.wall_minutes`), for the sentence of `crew.budget.wall_time`.
  final int? wallMinutes;

  /// The crewmate whose task handed this one over (`run.parent.crewmate`), for a task a delegation made (`source:
  /// delegation`); `null` for any other.
  final String? delegatedFrom;

  /// The task this one waits for because it delegated with `wait` (`run.waiting_on` of kind `child`, its `ref`).
  final String? waitingOnChild;

  /// The engine account that carried it (`run.account`): its label, empty for the default sign-in; `null` when the server
  /// has one account only.
  final String? ranOn;

  /// What a delegated task may spend (`run.budget`): tokens and US dollars; `null` when nothing was carved.
  final int? budgetTokens;
  final double? budgetUsd;
  final int? startedAt;
  final int? finishedAt;
  final List<CrewmateStep> steps;
  final TaskAction? action;
  final String? replyFull;
  final bool summarized;

  /// The agent's live title for the work (omp session title).
  final String? title;

  /// Repo being downloaded before the task can start (e.g. "codeatlasdev/ui").
  final String? preparing;

  /// Why a queued task is not starting yet ("server busy": every agent slot of the crew server is
  /// taken); gone once it starts.
  final String? waitingFor;

  /// IANA timezone stamped when the task was created.
  final String? tz;

  /// The GitHub issue, PR or comment this task answers (a task from a GitHub automation).
  final GithubOrigin? origin;

  /// Set once a server restart interrupted the task and it was started again.
  final bool resumed;

  /// How many restarts interrupted it (the server fails it after too many).
  final int restarts;

  /// Images sent with the prompt: records only. The bytes are fetched with `crewmate_attachment`
  /// (`features/crew/chat/attachments.dart`).
  final List<TaskAttachment> attachments;

  /// The task changes what people see: it needs two captures the agent took to be done (`prove_ui`).
  final bool ui;

  /// The task only looks: hostd refuses every call that changes a file or reaches outside the work tree, in every permission mode.
  /// An older crew server never sends it.
  final bool readOnly;

  /// How many calls hostd refused this read-only task; some means the "Run again with changes allowed" card.
  final int readOnlyRefused;

  /// The question the agent is blocked on (`ask_user`), while the task runs.
  final AskRequest? ask;

  /// What is read aloud when the task finishes (hostd's `spoken`, at most 300 characters, no code or paths).
  /// Empty: nothing is said. An older hostd sends nothing, which is the same.
  final String spoken;

  /// Branch, pull request, files, gate and captures of a task that ended; null when it left nothing to review (an
  /// older crew server sends none).
  final TaskReview? review;

  /// Who wrote the prompt, on a server with members (#1316); null on a server with none.
  final CrewAuthor? author;

  /// The agent that wrote the prompt; null: a person.
  final String? from;

  /// Who picked or typed the answer of a `choose` or `input` card, and from where (#1316).
  final CrewAnswerer? answerBy;

  /// The end user of an app a `choose` or `input` card is a question to (#1394): only they answer it; the card is read-only here.
  final CrewAuthor? forEndUser;

  const CrewmateTask({
    required this.id,
    required this.ts,
    required this.source,
    required this.prompt,
    required this.state,
    this.pane,
    this.result,
    this.error,
    this.errorCode,
    this.wallMinutes,
    this.delegatedFrom,
    this.waitingOnChild,
    this.ranOn,
    this.budgetTokens,
    this.budgetUsd,
    this.startedAt,
    this.finishedAt,
    this.steps = const [],
    this.action,
    this.replyFull,
    this.summarized = false,
    this.title,
    this.preparing,
    this.waitingFor,
    this.tz,
    this.origin,
    this.resumed = false,
    this.restarts = 0,
    this.attachments = const [],
    this.ui = false,
    this.readOnly = false,
    this.readOnlyRefused = 0,
    this.ask,
    this.spoken = '',
    this.review,
    this.author,
    this.from,
    this.answerBy,
    this.forEndUser,
    this.deliveries = const [],
    this.endedBecause,
    this.needs = const [],
    this.outcome,
  });

  /// `quiet` for a run that ended with nothing to report: nobody is told (#690).
  final String? outcome;

  /// Whether the message about it reached each person, why it did not finish, and what a refused tool needs.
  final List<TaskDelivery> deliveries;
  final TaskEnded? endedBecause;
  final List<TaskNeed> needs;

  /// The states this build knows; any other is one a newer crew server added ("Update Atlas to see this").
  static const knownStates = {
    'queued',
    'running',
    'done',
    'failed',
    'cancelled',
    'waiting_action',
  };

  bool get stateKnown => knownStates.contains(state);

  /// The line of a queued task: a bare "Queued", or why it is not starting ("Queued · server busy").
  String queuedLabel(AppLocalizations l) => waitingFor == null
      ? l.mobile_crew_chat_task_queued
      : l.mobile_crew_chat_task_queued_waiting(waitingFor!);

  /// The images the owner sent with the prompt (shown under it).
  List<TaskAttachment> get ownerImages => [
    for (final a in attachments)
      if (!a.fromAgent) a,
  ];

  /// The captures the agent took (shown on its card and under its reply).
  List<TaskAttachment> get agentImages => [
    for (final a in attachments)
      if (a.fromAgent) a,
  ];

  factory CrewmateTask.fromJson(Map<String, dynamic> j) => CrewmateTask(
    id: j['id'] as String? ?? '',
    ts: (j['ts'] as num?)?.toInt() ?? 0,
    source: j['source'] as String? ?? '',
    prompt: j['prompt'] as String? ?? '',
    state: j['state'] as String? ?? 'queued',
    pane: j['pane'] as String?,
    result: j['result'] as String?,
    error: j['error'] as String?,
    errorCode: j['error_code'] as String?,
    wallMinutes:
        ((j['run'] as Map?)?['budget'] as Map?)?['wall_minutes'] as int?,
    delegatedFrom: _delegatedFrom(j),
    waitingOnChild: _waitingOnChild(j),
    ranOn: _ranOn(j),
    budgetTokens: _runBudget(j)?['tokens'] is num
        ? (_runBudget(j)!['tokens'] as num).toInt()
        : null,
    budgetUsd: _runBudget(j)?['usd'] is num
        ? (_runBudget(j)!['usd'] as num).toDouble()
        : null,
    startedAt: (j['started_at'] as num?)?.toInt(),
    finishedAt: (j['finished_at'] as num?)?.toInt(),
    steps: [
      for (final s in (j['steps'] as List<dynamic>?) ?? const [])
        CrewmateStep.fromJson((s as Map).cast<String, dynamic>()),
    ],
    action: j['action'] == null
        ? null
        : TaskAction.fromJson((j['action'] as Map).cast<String, dynamic>()),
    replyFull: j['reply_full'] as String?,
    summarized: j['summarized'] as bool? ?? false,
    title: j['title'] as String?,
    preparing: j['preparing'] as String?,
    waitingFor: j['waiting_for'] as String?,
    tz: j['tz'] as String?,
    origin: j['origin'] == null
        ? null
        : GithubOrigin.fromJson((j['origin'] as Map).cast<String, dynamic>()),
    resumed: j['resumed'] as bool? ?? false,
    restarts: (j['restarts'] as num?)?.toInt() ?? 0,
    attachments: [
      for (final a in (j['attachments'] as List<dynamic>?) ?? const [])
        TaskAttachment.fromJson((a as Map).cast<String, dynamic>()),
    ],
    ui: j['ui'] as bool? ?? false,
    readOnly: j['read_only'] as bool? ?? false,
    readOnlyRefused: (j['read_only_refused'] as num?)?.toInt() ?? 0,
    ask: j['ask'] == null
        ? null
        : AskRequest.fromJson((j['ask'] as Map).cast<String, dynamic>()),
    spoken: j['spoken'] as String? ?? '',
    review: j['review'] == null
        ? null
        : TaskReview.fromJson((j['review'] as Map).cast<String, dynamic>()),
    author: CrewAuthor.tryParse(j['author']),
    from: (j['from'] as Map?)?['name'] as String?,
    answerBy: CrewAnswerer.tryParse(j['answer_by']),
    forEndUser: CrewAuthor.tryParse(j['for_end_user']),
    deliveries: [
      for (final d in (j['deliveries'] as List<dynamic>?) ?? const [])
        TaskDelivery.fromJson((d as Map).cast<String, dynamic>()),
    ],
    endedBecause: j['ended_because'] == null
        ? null
        : TaskEnded.fromJson(
            (j['ended_because'] as Map).cast<String, dynamic>(),
          ),
    outcome: j['outcome'] as String?,
    needs: [
      for (final n in (j['needs'] as List<dynamic>?) ?? const [])
        TaskNeed.fromJson((n as Map).cast<String, dynamic>()),
    ],
  );
}

/// What happened to the message about a task, for one person on one channel (hostd `crew::delivery`). Unix seconds.
class TaskDelivery {
  const TaskDelivery({
    required this.who,
    required this.channel,
    required this.state,
    required this.at,
    this.reason,
    this.until,
  });

  final String who;
  final String channel;
  final String state; // sent|failed|held|skipped, or one a newer hostd added
  final int at;
  final String? reason;
  final int? until;

  factory TaskDelivery.fromJson(Map<String, dynamic> j) => TaskDelivery(
    who: j['who'] as String? ?? '',
    channel: j['channel'] as String? ?? '',
    state: j['state'] as String? ?? '',
    at: (j['at'] as num?)?.toInt() ?? 0,
    reason: j['reason'] as String?,
    until: (j['until'] as num?)?.toInt(),
  );
}

/// Why a task did not finish and where it stopped (hostd `crew::ended`).
class TaskEnded {
  const TaskEnded({
    required this.cause,
    this.detail,
    this.stoppedAt,
    this.item,
    this.of,
  });

  /// The `class` code.
  final String cause;
  final String? detail;
  final String? stoppedAt;
  final int? item;
  final int? of;

  factory TaskEnded.fromJson(Map<String, dynamic> j) => TaskEnded(
    cause: j['class'] as String? ?? 'unknown',
    detail: j['detail'] as String?,
    stoppedAt: j['stopped_at'] as String?,
    item: (j['item'] as num?)?.toInt(),
    of: (j['of'] as num?)?.toInt(),
  );
}

/// What a tool that keeps being refused needs from the owner (hostd `crew::refusals`).
class TaskNeed {
  const TaskNeed({
    required this.kind,
    required this.what,
    required this.tool,
    this.label,
  });

  final String kind;
  final String what;
  final String tool;
  final String? label;

  factory TaskNeed.fromJson(Map<String, dynamic> j) => TaskNeed(
    kind: j['kind'] as String? ?? '',
    what: j['what'] as String? ?? '',
    tool: j['tool'] as String? ?? '',
    label: j['label'] as String?,
  );
}

/// Where a task from GitHub came from and where its reply goes (hostd `GithubOrigin`).
class GithubOrigin {
  final String repo;

  /// mention | issue_assigned | ci_failed | pr_review_comment | pr_opened | pr_review_requested | issue_opened |
  /// ci_passed | pr_synchronize | issue_comment | workflow_run | deployment_status, or a kind a newer crew server added (nothing here switches on it, so it is read as
  /// sent).
  final String kind;
  final int? number;
  final int? commentId;
  final String? branch;

  /// The branch a PR merges into (the PR kinds).
  final String? base;
  final int? replyCommentId;

  const GithubOrigin({
    required this.repo,
    required this.kind,
    this.number,
    this.commentId,
    this.branch,
    this.base,
    this.replyCommentId,
  });

  factory GithubOrigin.fromJson(Map<String, dynamic> j) => GithubOrigin(
    repo: j['repo'] as String? ?? '',
    kind: j['kind'] as String? ?? '',
    number: (j['number'] as num?)?.toInt(),
    commentId: (j['comment_id'] as num?)?.toInt(),
    branch: j['branch'] as String?,
    base: j['base'] as String?,
    replyCommentId: (j['reply_comment_id'] as num?)?.toInt(),
  );
}
