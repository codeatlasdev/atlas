/// The typed events of a task's run (`crew_run`, hostd's `crew::run_events`, N2) and the attention list
/// (`crew_attention`) as the phone reads them: parsing a line, folding the lines of a task into tool rows, noticing a
/// missed one. Pure Dart: the contract tests feed it the fixtures hostd's own serializer wrote
/// (`testdata/crew/crew_run_*.json`, `crew_attention_*.json`).
library;

import 'package:atlas_mobile/core/protocol/crew_prs.dart';
import 'package:atlas_mobile/core/protocol/crew_author.dart';

part 'crew_run_events.dart';
part 'crew_run_items.dart';

/// The capability a crew server reports in `info.caps` when it pushes run events and lists what needs a person.
const runEventsCap = 'crew_run_events';

/// What a tool row says of a call. `ok` is also a call whose engine did not say how it ended (hostd's `ok: null`).
enum ToolStatus { running, ok, failed }

/// What happened while the person was not looking.
typedef RunAway = ({int steps, int pictures});

/// What the phone knows of one task's run. Immutable: [apply] returns the next state.
class RunState {
  const RunState({
    this.seq = 0,
    this.gen = 0,
    this.items = const [],
    this.phase,
    this.waitingOn,
    this.held = const {},
    this.text,
    this.more = false,
    this.rich = false,
    this.thinking,
    this.compacting,
    this.retry,
    this.stalledSince,
    this.context,
    this.away,
  });

  /// The newest sequence number applied; the next one hostd pushes is this plus one.
  final int seq;

  /// The numbering [seq] is in ([RunLine.gen]); a line of a higher one starts the task's run over.
  final int gen;
  final List<RunItem> items;
  final String? phase;
  final String? waitingOn;

  /// Held calls that wait for a person: request id to tool.
  final Map<String, String> held;
  final String? text;

  /// A `crew_run_since` reply was cut short: there are more events after [seq].
  final bool more;

  /// The server says what it is doing in words (verbs, messages, pictures): an older one only lists calls, and the
  /// thread shows what it always did.
  final bool rich;

  /// The id of the thought in progress (never the thought).
  final String? thinking;

  /// When a compaction of the context began, while it runs.
  final int? compacting;

  /// The wait before the engine tries its provider again, and when it was said.
  final ({RunRetrying event, int at})? retry;

  /// Since when the engine has sent nothing.
  final int? stalledSince;
  final RunContext? context;
  final RunAway? away;

  List<ToolRow> get rows => [...items.whereType<ToolRow>()];

  RunState copyWith({
    int? seq,
    int? gen,
    List<RunItem>? items,
    String? phase,
    String? Function()? waitingOn,
    Map<String, String>? held,
    String? text,
    bool? more,
    bool? rich,
    String? Function()? thinking,
    int? Function()? compacting,
    ({RunRetrying event, int at})? Function()? retry,
    int? Function()? stalledSince,
    RunContext? context,
    RunAway? Function()? away,
  }) => RunState(
    seq: seq ?? this.seq,
    gen: gen ?? this.gen,
    items: items ?? this.items,
    phase: phase ?? this.phase,
    waitingOn: waitingOn == null ? this.waitingOn : waitingOn(),
    held: held ?? this.held,
    text: text ?? this.text,
    more: more ?? this.more,
    rich: rich ?? this.rich,
    thinking: thinking == null ? this.thinking : thinking(),
    compacting: compacting == null ? this.compacting : compacting(),
    retry: retry == null ? this.retry : retry(),
    stalledSince: stalledSince == null ? this.stalledSince : stalledSince(),
    context: context ?? this.context,
    away: away == null ? this.away : away(),
  );

  /// The call the crewmate is in the middle of: the newest row still running.
  ToolRow? get current {
    for (final r in items.reversed) {
      if (r is ToolRow && r.status == ToolStatus.running) return r;
    }
    return null;
  }

  /// The steps and pictures that came after event [mark].
  RunAway since(int mark) => (
    steps: items.where((i) => i is ToolRow && i.seq > mark).length,
    pictures: items
        .where((i) => i is PictureItem && i.seq > mark && i.origin != 'person')
        .length,
  );

  /// [line] applied. `gap`: it is not the next one (the phone opened while the task ran, or a push was lost): the
  /// state is as it was and the caller reads `crew_run_since` from [seq]. A line already applied changes nothing. A line
  /// of a newer [RunLine.gen] whose number this state has passed is the numbering starting over (hostd restarted with
  /// its events file full, #984): the run is read from this line on, and the rows of the lost stretch are dropped (a
  /// call that ended in it would stay running for ever).
  ({RunState state, bool gap}) apply(RunLine line) {
    if (line.seq <= seq) {
      if (line.gen <= gen) return (state: this, gap: false);
      return (
        state: RunState(gen: line.gen)._fold(line).copyWith(seq: line.seq),
        gap: false,
      );
    }
    if (line.seq != seq + 1) return (state: this, gap: true);
    return (
      state: _fold(line)
          .copyWith(seq: line.seq, gen: line.gen > gen ? line.gen : gen),
      gap: false,
    );
  }

  RunState _fold(RunLine line) {
    final e = line.event;
    if (e is RunUnknown) return this;
    // Any other event says the engine moved on; so does it say a retry is over, unless it is only the context filling.
    var s = this;
    if (e is! RunStalled) {
      s = s.copyWith(stalledSince: () => null);
      if (e is! RunRetrying && e is! RunContext) {
        s = s.copyWith(retry: () => null);
      }
    }
    return s._apply(line);
  }

  /// [item] in place of the one [same] finds, else at the end.
  RunState _put(RunItem item, bool Function(RunItem) same) {
    final i = items.lastIndexWhere(same);
    final next = [...items];
    i < 0 ? next.add(item) : next[i] = item;
    return copyWith(items: next, rich: true);
  }

  RunState _apply(RunLine line) {
    final e = line.event;
    switch (e) {
      case ToolStarted():
        return _toolStarted(e, line);
      case ToolEnded():
        return _toolEnded(e, line);
      case ApprovalHeld():
        return copyWith(held: {...held, e.req: e.tool});
      case ApprovalResolved():
        return copyWith(held: {...held}..remove(e.req));
      case RunPhaseChanged():
        return copyWith(phase: e.phase, waitingOn: () => e.on);
      case RunText():
        return copyWith(text: e.text);
      case RunMessage():
        return _put(
          MessageItem(
            id: e.id,
            text: e.text,
            last: e.last,
            truncated: e.truncated,
            seq: line.seq,
            at: line.ts,
            parent: e.parent,
          ),
          (i) => i is MessageItem && i.id == e.id,
        );
      case RunReasoning():
        return copyWith(rich: true, thinking: () => e.done ? null : e.id);
      case RunChild():
        return _child(e, line);
      case RunNotice():
        return _notice(e, line);
      case RunContext():
        return copyWith(rich: true, context: e);
      case RunRetrying():
        return copyWith(retry: () => (event: e, at: line.ts));
      case RunStalled():
        return copyWith(stalledSince: () => line.ts - e.secs * 1000);
      case RunPicture():
        return _pictureSaid(e, line);
      case RunUnknown():
        return this;
    }
  }

  RunState _toolStarted(ToolStarted e, RunLine line) {
    // The same id again while its row still runs is the same call; after it ended it is a new one.
    if (items.any(
      (r) =>
          r is ToolRow &&
          r.callId == e.callId &&
          r.status == ToolStatus.running,
    )) {
      return this;
    }
    return copyWith(
      rich: rich || e.verb != null || e.parent != null,
      items: [
        ...items,
        ToolRow(
          callId: e.callId,
          tool: e.tool,
          summary: (e.summary?.isEmpty ?? true) ? null : e.summary,
          status: ToolStatus.running,
          startedAt: line.ts,
          verb: e.verb,
          object: e.object,
          seq: line.seq,
          parent: e.parent,
        ),
      ],
    );
  }

  RunState _toolEnded(ToolEnded e, RunLine line) {
    final status = e.ok == false ? ToolStatus.failed : ToolStatus.ok;
    final i = items.lastIndexWhere(
      (r) =>
          r is ToolRow &&
          r.callId == e.callId &&
          r.status == ToolStatus.running,
    );
    if (i < 0) {
      // Its start was not seen (a hook that only reports the end): a finished row.
      return copyWith(
        items: [
          ...items,
          ToolRow(
            callId: e.callId,
            tool: e.tool,
            summary: (e.summary?.isEmpty ?? true) ? null : e.summary,
            status: status,
            startedAt: line.ts,
            durationMs: e.durationMs,
            files: e.files,
            seq: line.seq,
            parent: e.parent,
          ),
        ],
      );
    }
    final next = [...items];
    next[i] = (items[i] as ToolRow).ended(status, e.durationMs, files: e.files);
    return copyWith(items: next);
  }

  RunState _child(RunChild e, RunLine line) {
    final c = e.child;
    final held = items.whereType<ChildItem>().where((i) => i.id == c.id);
    final was = held.isEmpty ? null : held.last;
    return _put(
      ChildItem(
        id: c.id,
        kind: c.kind,
        name: c.name,
        state: c.state,
        title: c.title,
        agent: c.agent,
        crewmateId: c.crewmateId,
        taskId: c.taskId,
        chat: c.chat,
        result: c.result,
        seq: was?.seq ?? line.seq,
        at: was?.at ?? line.ts,
        endedAt: c.alive ? null : line.ts,
        parent: c.parent,
      ),
      (i) => i is ChildItem && i.id == c.id,
    );
  }

  RunState _notice(RunNotice e, RunLine line) {
    if (!knownNotices.contains(e.code)) return this;
    if (e.code == 'compaction' && e.params['state'] == 'start') {
      return copyWith(rich: true, compacting: () => line.ts);
    }
    return copyWith(
      rich: true,
      compacting: e.code == 'compaction' ? () => null : null,
      items: [
        ...items,
        NoticeItem(code: e.code, params: e.params, seq: line.seq, at: line.ts),
      ],
    );
  }

  RunState _pictureSaid(RunPicture e, RunLine line) {
    final p = e.picture;
    // A capture is said once; a replay of the same reference is the same picture.
    if (p.hash != null &&
        items.any((i) => i is PictureItem && i.hash == p.hash)) {
      return this;
    }
    return copyWith(
      rich: true,
      items: [
        ...items,
        PictureItem(
          hash: p.hash,
          name: p.name,
          state: p.state,
          width: p.width,
          height: p.height,
          bytes: p.bytes,
          origin: p.origin,
          alt: p.alt,
          target: p.target,
          callId: p.callId,
          seq: line.seq,
          at: line.ts,
          parent: p.parent,
        ),
      ],
    );
  }

  /// The state after a `crew_run_since` reply `{events, more}`: its events applied in order.
  RunState applySince(Map<String, dynamic> reply) {
    var s = this;
    for (final raw in (reply['events'] as List?) ?? const []) {
      final line = RunLine.tryParse(raw);
      if (line != null) s = s.apply(line).state;
    }
    return s.copyWith(more: reply['more'] == true);
  }
}

/// What kind of thing waits for a person: `approval` (a held call), `question` (`ask_user`), `card` (a parked task),
/// `budget` (a budget stop), `failed`; `unknown` for a kind a newer crew server has.
enum AttentionKind {
  approval,
  question,
  card,
  budget,
  failed,
  needs,
  mergeReady,
  unknown,
}

/// What answering takes: the command (`via`) and the values it accepts, or a free `input` (`text`, `secret`).
class AttentionAnswer {
  const AttentionAnswer({
    required this.via,
    this.values = const [],
    this.input,
    this.req,
  });

  final String via;
  final List<String> values;
  final String? input;
  final String? req;

  factory AttentionAnswer.fromJson(Object? j) {
    final m = j is Map ? j.cast<String, dynamic>() : const <String, dynamic>{};
    return AttentionAnswer(
      via: m['via'] as String? ?? '',
      values: [for (final v in (m['values'] as List?) ?? const []) '$v'],
      input: m['input'] as String?,
      req: m['req'] as String?,
    );
  }
}

/// One thing that needs a person (`crew_attention`), oldest first as hostd sends them.
class AttentionEntry {
  const AttentionEntry({
    required this.id,
    required this.kind,
    required this.crewmateId,
    required this.crewmateName,
    required this.taskId,
    required this.since,
    required this.ageS,
    required this.answer,
    this.actionKind,
    this.tool,
    this.errorCode,
    this.forMember,
    this.askedBy,
    this.forEndUser,
    this.prs = const [],
    this.ready = 0,
  });

  final String id;
  final AttentionKind kind;

  /// The card's `kind` for `card` and `budget`.
  final String? actionKind;
  final String crewmateId;
  final String crewmateName;
  final String taskId;

  /// The tool of a held call (never what it is for).
  final String? tool;

  /// When it began, milliseconds since the epoch.
  final int since;

  /// Seconds it had waited by hostd's clock when the list was read.
  final int ageS;
  final String? errorCode;
  final AttentionAnswer answer;

  /// On a server with members (#1316): the member it is for, who answers it (`for`), and who asked for the work.
  final String? forMember;
  final CrewAuthor? askedBy;

  /// The end user of an app a `choose` or `input` card is a question to (#1394): only they answer it, members read it.
  final CrewAuthor? forEndUser;

  /// `merge_ready` (#1236): the pull requests of one repository, and how many of them are ready.
  final List<ReadyPr> prs;
  final int ready;

  factory AttentionEntry.fromJson(Map<String, dynamic> j) => AttentionEntry(
    id: j['id'] as String? ?? '',
    kind: AttentionKind.values.firstWhere(
      (k) =>
          (k == AttentionKind.mergeReady ? 'merge_ready' : k.name) ==
              j['kind'] &&
          k != AttentionKind.unknown,
      orElse: () => AttentionKind.unknown,
    ),
    actionKind: j['action_kind'] as String?,
    crewmateId: j['crewmate_id'] as String? ?? '',
    crewmateName: j['crewmate_name'] as String? ?? '',
    taskId: j['task_id'] as String? ?? '',
    tool: j['tool'] as String?,
    since: ((j['since'] as num?)?.toInt() ?? 0) * 1000,
    ageS: (j['age_s'] as num?)?.toInt() ?? 0,
    errorCode: j['error_code'] as String?,
    answer: AttentionAnswer.fromJson(j['answer']),
    forMember: j['for'] as String?,
    askedBy: CrewAuthor.tryParse(j['asked_by']),
    forEndUser: CrewAuthor.tryParse(j['for_end_user']),
    prs: [
      for (final p in (j['prs'] as List?) ?? const [])
        ReadyPr.fromJson((p as Map).cast()),
    ],
    ready: (j['ready'] as num?)?.toInt() ?? 0,
  );

  /// Whether it asks the owner to do something now: every entry but a `merge_ready` whose pull requests are all
  /// blocked. What counts entries counts these.
  bool get asks => !(kind == AttentionKind.mergeReady && ready == 0);

  /// How long it has waited at [now], counting from [readAt], when the list was read.
  Duration age(DateTime readAt, DateTime now) =>
      Duration(seconds: ageS) +
      (now.isAfter(readAt) ? now.difference(readAt) : Duration.zero);
}

/// The entries of a `crew_attention` reply, or null when it is not a list (an error, never an empty list).
List<AttentionEntry>? parseAttention(Object? reply) {
  final entries = reply is Map ? reply['entries'] : null;
  if (entries is! List) return null;
  return [for (final e in entries) AttentionEntry.fromJson((e as Map).cast())];
}

/// The count of a `crew_attention` push, null for any other event.
int? attentionPushCount(Map<String, dynamic> e) =>
    e['ev'] == 'crew_attention' ? (e['count'] as num?)?.toInt() : null;
