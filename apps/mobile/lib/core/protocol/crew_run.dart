/// The typed events of a task's run (`crew_run`, hostd's `crew::run_events`, N2) and the attention list
/// (`crew_attention`) as the phone reads them: parsing a line, folding the lines of a task into tool rows, noticing a
/// missed one. Pure Dart: the contract tests feed it the fixtures hostd's own serializer wrote
/// (`testdata/crew/crew_run_*.json`, `crew_attention_*.json`).
library;

import 'package:atlas_mobile/core/protocol/crew_prs.dart';
import 'package:atlas_mobile/core/protocol/crew_author.dart';

/// The capability a crew server reports in `info.caps` when it pushes run events and lists what needs a person.
const runEventsCap = 'crew_run_events';

/// What a tool row says of a call. `ok` is also a call whose engine did not say how it ended (hostd's `ok: null`).
enum ToolStatus { running, ok, failed }

/// A tool call as a row.
class ToolRow {
  const ToolRow({
    required this.callId,
    required this.tool,
    required this.status,
    required this.startedAt,
    this.summary,
    this.durationMs,
  });

  final String callId;
  final String tool;
  final String? summary;
  final ToolStatus status;
  final int? durationMs;

  /// Milliseconds since the epoch, hostd's clock.
  final int startedAt;

  ToolRow ended(ToolStatus status, int? durationMs) => ToolRow(
    callId: callId,
    tool: tool,
    summary: summary,
    status: status,
    startedAt: startedAt,
    durationMs: durationMs,
  );
}

/// One event of a run: the `event` of a `crew_run` push. [RunUnknown] is a type this build has never seen.
sealed class RunEvent {
  const RunEvent();

  factory RunEvent.fromJson(Map<String, dynamic> j) {
    String s(String k) => j[k] as String? ?? '';
    switch (j['type']) {
      case 'tool_started':
        return ToolStarted(s('call_id'), s('tool'), j['summary'] as String?);
      case 'tool_ended':
        return ToolEnded(
          s('call_id'),
          s('tool'),
          j['ok'] as bool?,
          (j['duration_ms'] as num?)?.toInt(),
          j['summary'] as String?,
        );
      case 'approval_held':
        return ApprovalHeld(
          s('req'),
          s('tool'),
          ((j['expires_at'] as num?)?.toInt() ?? 0) * 1000,
        );
      case 'approval_resolved':
        return ApprovalResolved(s('req'), s('decision'), s('source'));
      case 'phase':
        return RunPhaseChanged(
          runPhases.contains(j['phase']) ? j['phase'] as String : 'unknown',
        );
      case 'text':
        return RunText(s('text'));
      default:
        return const RunUnknown();
    }
  }
}

/// The phases of a task as hostd names them.
const runPhases = {
  'queued',
  'running',
  'waiting',
  'done',
  'failed',
  'cancelled',
};

class ToolStarted extends RunEvent {
  const ToolStarted(this.callId, this.tool, this.summary);
  final String callId;
  final String tool;
  final String? summary;
}

class ToolEnded extends RunEvent {
  const ToolEnded(
    this.callId,
    this.tool,
    this.ok,
    this.durationMs,
    this.summary,
  );
  final String callId;
  final String tool;
  final bool? ok;
  final int? durationMs;
  final String? summary;
}

class ApprovalHeld extends RunEvent {
  const ApprovalHeld(this.req, this.tool, this.expiresAt);
  final String req;
  final String tool;
  final int expiresAt;
}

class ApprovalResolved extends RunEvent {
  const ApprovalResolved(this.req, this.decision, this.source);
  final String req;
  final String decision;
  final String source;
}

class RunPhaseChanged extends RunEvent {
  const RunPhaseChanged(this.phase);
  final String phase;
}

class RunText extends RunEvent {
  const RunText(this.text);
  final String text;
}

class RunUnknown extends RunEvent {
  const RunUnknown();
}

/// One `crew_run` push (or one element of a `crew_run_since` reply), the clock in milliseconds.
class RunLine {
  const RunLine({
    required this.crewmateId,
    required this.taskId,
    required this.seq,
    required this.ts,
    required this.event,
    this.gen = 0,
  });

  final String crewmateId;
  final String taskId;
  final int seq;

  /// The numbering this line belongs to: 0 until a restart of hostd started it over (`gen` of the line, absent: 0).
  final int gen;
  final int ts;
  final RunEvent event;

  /// The line in [j], or null when it is not one (no task, no sequence): never throws on what a newer hostd sends.
  static RunLine? tryParse(Object? j) {
    if (j is! Map) return null;
    final seq = j['seq'];
    final task = j['task_id'];
    final event = j['event'];
    if (seq is! num || task is! String || event is! Map) return null;
    return RunLine(
      crewmateId: j['crewmate_id'] as String? ?? '',
      taskId: task,
      seq: seq.toInt(),
      gen: (j['gen'] as num?)?.toInt() ?? 0,
      ts: ((j['ts'] as num?)?.toInt() ?? 0) * 1000,
      event: RunEvent.fromJson(event.cast<String, dynamic>()),
    );
  }
}

/// What the phone knows of one task's run. Immutable: [apply] returns the next state.
class RunState {
  const RunState({
    this.seq = 0,
    this.gen = 0,
    this.rows = const [],
    this.phase,
    this.held = const {},
    this.text,
    this.more = false,
  });

  /// The newest sequence number applied; the next one hostd pushes is this plus one.
  final int seq;

  /// The numbering [seq] is in ([RunLine.gen]); a line of a higher one starts the task's run over.
  final int gen;
  final List<ToolRow> rows;
  final String? phase;

  /// Held calls that wait for a person: request id to tool.
  final Map<String, String> held;
  final String? text;

  /// A `crew_run_since` reply was cut short: there are more events after [seq].
  final bool more;

  RunState _copy({
    int? seq,
    int? gen,
    List<ToolRow>? rows,
    String? phase,
    Map<String, String>? held,
    String? text,
    bool? more,
  }) => RunState(
    seq: seq ?? this.seq,
    gen: gen ?? this.gen,
    rows: rows ?? this.rows,
    phase: phase ?? this.phase,
    held: held ?? this.held,
    text: text ?? this.text,
    more: more ?? this.more,
  );

  /// The call the crewmate is in the middle of: the newest row still running.
  ToolRow? get current {
    for (final r in rows.reversed) {
      if (r.status == ToolStatus.running) return r;
    }
    return null;
  }

  /// [line] applied. `gap`: it is not the next one (the phone opened while the task ran, or a push was lost): the
  /// state is as it was and the caller reads `crew_run_since` from [seq]. A line already applied changes nothing. A line
  /// of a newer [RunLine.gen] whose number this state has passed is the numbering starting over (hostd restarted with
  /// its events file full, #984): the run is read from this line on, and the rows of the lost stretch are dropped (a
  /// call that ended in it would stay running for ever).
  ({RunState state, bool gap}) apply(RunLine line) {
    if (line.seq <= seq) {
      if (line.gen <= gen) return (state: this, gap: false);
      return (
        state: RunState(gen: line.gen)._fold(line)._copy(seq: line.seq),
        gap: false,
      );
    }
    if (line.seq != seq + 1) return (state: this, gap: true);
    return (
      state: _fold(line)
          ._copy(seq: line.seq, gen: line.gen > gen ? line.gen : gen),
      gap: false,
    );
  }

  RunState _fold(RunLine line) {
    final e = line.event;
    switch (e) {
      case ToolStarted():
        // The same id again while its row still runs is the same call; after it ended it is a new one.
        if (rows.any(
          (r) => r.callId == e.callId && r.status == ToolStatus.running,
        )) {
          return this;
        }
        return _copy(
          rows: [
            ...rows,
            ToolRow(
              callId: e.callId,
              tool: e.tool,
              summary: (e.summary?.isEmpty ?? true) ? null : e.summary,
              status: ToolStatus.running,
              startedAt: line.ts,
            ),
          ],
        );
      case ToolEnded():
        final status = e.ok == false ? ToolStatus.failed : ToolStatus.ok;
        final i = rows.lastIndexWhere(
          (r) => r.callId == e.callId && r.status == ToolStatus.running,
        );
        if (i < 0) {
          // Its start was not seen (a hook that only reports the end): a finished row.
          return _copy(
            rows: [
              ...rows,
              ToolRow(
                callId: e.callId,
                tool: e.tool,
                summary: (e.summary?.isEmpty ?? true) ? null : e.summary,
                status: status,
                startedAt: line.ts,
                durationMs: e.durationMs,
              ),
            ],
          );
        }
        final next = [...rows];
        next[i] = rows[i].ended(status, e.durationMs);
        return _copy(rows: next);
      case ApprovalHeld():
        return _copy(held: {...held, e.req: e.tool});
      case ApprovalResolved():
        return _copy(held: {...held}..remove(e.req));
      case RunPhaseChanged():
        return _copy(phase: e.phase);
      case RunText():
        return _copy(text: e.text);
      case RunUnknown():
        return this;
    }
  }

  /// The state after a `crew_run_since` reply `{events, more}`: its events applied in order.
  RunState applySince(Map<String, dynamic> reply) {
    var s = this;
    for (final raw in (reply['events'] as List?) ?? const []) {
      final line = RunLine.tryParse(raw);
      if (line != null) s = s.apply(line).state;
    }
    return s._copy(more: reply['more'] == true);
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
