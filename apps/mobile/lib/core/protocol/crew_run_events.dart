/// The events of a run as hostd writes them.
part of 'crew_run.dart';

/// One event of a run: the `event` of a `crew_run` push. [RunUnknown] is a type this build has never seen.
sealed class RunEvent {
  const RunEvent();

  factory RunEvent.fromJson(Map<String, dynamic> j) {
    String s(String k) => j[k] as String? ?? '';
    int? n(String k) => (j[k] as num?)?.toInt();
    switch (j['type']) {
      case 'tool_started':
        return ToolStarted(
          s('call_id'),
          s('tool'),
          j['summary'] as String?,
          verb: j['verb'] as String?,
          object: j['object'] as String?,
          parent: j['parent'] as String?,
        );
      case 'tool_ended':
        return ToolEnded(
          s('call_id'),
          s('tool'),
          j['ok'] as bool?,
          n('duration_ms'),
          j['summary'] as String?,
          parent: j['parent'] as String?,
          files: _files(j['files']),
        );
      case 'approval_held':
        return ApprovalHeld(s('req'), s('tool'), (n('expires_at') ?? 0) * 1000);
      case 'approval_resolved':
        return ApprovalResolved(s('req'), s('decision'), s('source'));
      case 'phase':
        return RunPhaseChanged(
          runPhases.contains(j['phase']) ? j['phase'] as String : 'unknown',
          on: j['on'] as String?,
        );
      case 'text':
        return RunText(s('text'));
      case 'message':
        return RunMessage(
          s('id'),
          s('text'),
          last: j['last'] == true,
          truncated: j['truncated'] == true,
          parent: j['parent'] as String?,
        );
      case 'reasoning':
        return RunReasoning(s('id'), j['done'] == true);
      case 'child':
        final task = j['task'] as Map?;
        return RunChild(
          ChildItem(
            id: s('id'),
            kind: s('kind'),
            name: s('name'),
            state: s('state'),
            title: j['title'] as String?,
            agent: j['agent'] as String?,
            crewmateId: task?['crewmate_id'] as String?,
            taskId: task?['task_id'] as String?,
            chat: j['chat'] as String?,
            result: j['result'] as String?,
            parent: j['parent'] as String?,
          ),
        );
      case 'notice':
        return RunNotice(s('code'), {
          for (final e in ((j['params'] as Map?) ?? const {}).entries)
            '${e.key}': '${e.value}',
        });
      case 'context':
        return RunContext(n('used') ?? 0, n('max') ?? 0);
      case 'retrying':
        return RunRetrying(
          s('why'),
          n('attempt') ?? 0,
          n('max') ?? 0,
          n('delay_ms') ?? 0,
        );
      case 'stalled':
        return RunStalled(n('secs') ?? 0);
      case 'picture':
        return RunPicture(_picture(j));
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
  const ToolStarted(
    this.callId,
    this.tool,
    this.summary, {
    this.verb,
    this.object,
    this.parent,
  });
  final String callId;
  final String tool;
  final String? summary;
  final String? verb;
  final String? object;
  final String? parent;
}

class ToolEnded extends RunEvent {
  const ToolEnded(
    this.callId,
    this.tool,
    this.ok,
    this.durationMs,
    this.summary, {
    this.parent,
    this.files = const [],
  });
  final String callId;
  final String tool;
  final bool? ok;
  final int? durationMs;
  final String? summary;
  final String? parent;
  final List<FileDelta> files;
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
  const RunPhaseChanged(this.phase, {this.on});
  final String phase;

  /// With `waiting`: `card`, `call`, `question` or `child`.
  final String? on;
}

class RunText extends RunEvent {
  const RunText(this.text);
  final String text;
}

class RunMessage extends RunEvent {
  const RunMessage(
    this.id,
    this.text, {
    this.last = false,
    this.truncated = false,
    this.parent,
  });
  final String id;
  final String text;
  final bool last;
  final bool truncated;
  final String? parent;
}

class RunReasoning extends RunEvent {
  const RunReasoning(this.id, this.done);
  final String id;
  final bool done;
}

class RunChild extends RunEvent {
  const RunChild(this.child);
  final ChildItem child;
}

class RunNotice extends RunEvent {
  const RunNotice(this.code, this.params);
  final String code;
  final Map<String, String> params;
}

class RunContext extends RunEvent {
  const RunContext(this.used, this.max);
  final int used;
  final int max;
}

class RunRetrying extends RunEvent {
  const RunRetrying(this.why, this.attempt, this.max, this.delayMs);
  final String why;
  final int attempt;
  final int max;
  final int delayMs;
}

class RunStalled extends RunEvent {
  const RunStalled(this.secs);
  final int secs;
}

class RunPicture extends RunEvent {
  const RunPicture(this.picture);
  final PictureItem picture;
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

List<FileDelta> _files(Object? files) => [
  for (final f in (files as List?) ?? const [])
    if (f is Map && f['path'] is String)
      FileDelta(
        f['path'] as String,
        f['op'] as String? ?? 'edited',
        (f['added'] as num?)?.toInt(),
        (f['removed'] as num?)?.toInt(),
      ),
];

PictureItem _picture(Map<String, dynamic> j) {
  int? n(String k) => (j[k] as num?)?.toInt();
  return PictureItem(
    hash: j['hash'] as String?,
    name: j['name'] as String?,
    state: j['state'] as String?,
    width: n('width'),
    height: n('height'),
    bytes: n('bytes') ?? 0,
    origin: j['origin'] as String? ?? 'tool',
    alt: j['alt'] as String?,
    target: j['target'] as String?,
    callId: j['call_id'] as String?,
    parent: j['parent'] as String?,
  );
}
