/// What a run's thread is made of.
part of 'crew_run.dart';

/// One thing of a run's thread, in the order it happened. [seq] is the event that brought it in, [at] hostd's clock
/// in milliseconds.
sealed class RunItem {
  const RunItem({this.seq = 0, this.at = 0, this.parent});

  final int seq;
  final int at;

  /// The child (a sub-agent's call id) this happened inside; null for the agent's own.
  final String? parent;
}

/// Whether a "changed file" is one: `agent://…`, `local://…` and any other URL scheme but `file://` are not.
bool isFilePath(String path) =>
    path.startsWith('file://') || !_scheme.hasMatch(path);
final _scheme = RegExp(r'^[A-Za-z][A-Za-z0-9+.-]*://');

/// One file a call changed.
class FileDelta {
  const FileDelta(this.path, this.op, this.added, this.removed);
  final String path;
  final String op;
  final int? added;
  final int? removed;
}

/// A tool call as a row.
class ToolRow extends RunItem {
  const ToolRow({
    required this.callId,
    required this.tool,
    required this.status,
    required this.startedAt,
    this.summary,
    this.durationMs,
    this.verb,
    this.object,
    this.files = const [],
    super.seq,
    super.parent,
  }) : super(at: startedAt);

  final String callId;
  final String tool;
  final String? summary;
  final ToolStatus status;
  final int? durationMs;

  /// What the call does, whatever the engine names its tool (`read`, `edit`, `run`, ...); null from an older server.
  final String? verb;

  /// What it does it to, when that is not the [summary].
  final String? object;
  final List<FileDelta> files;

  /// Milliseconds since the epoch, hostd's clock.
  final int startedAt;

  ToolRow ended(
    ToolStatus status,
    int? durationMs, {
    List<FileDelta> files = const [],
  }) => ToolRow(
    callId: callId,
    tool: tool,
    summary: summary,
    status: status,
    startedAt: startedAt,
    durationMs: durationMs,
    verb: verb,
    object: object,
    files: files,
    seq: seq,
    parent: parent,
  );
}

/// A complete message of the agent.
class MessageItem extends RunItem {
  const MessageItem({
    required this.id,
    required this.text,
    this.last = false,
    this.truncated = false,
    super.seq,
    super.at,
    super.parent,
  });
  final String id;
  final String text;
  final bool last;
  final bool truncated;
}

/// A picture by reference; the bytes are asked for with `crewmate_attachment` under [name].
class PictureItem extends RunItem {
  const PictureItem({
    this.hash,
    this.name,
    this.state,
    this.width,
    this.height,
    this.bytes = 0,
    this.origin = 'tool',
    this.alt,
    this.target,
    this.callId,
    super.seq,
    super.at,
    super.parent,
  });

  final String? hash;
  final String? name;

  /// `too_big` or `failed`: there was a picture that is not kept.
  final String? state;
  final int? width;
  final int? height;
  final int bytes;

  /// `person` (sent with the task), `browser`, `read`, `tool`.
  final String origin;
  final String? alt;
  final String? target;
  final String? callId;

  /// hostd keeps a thumbnail only for the pictures an engine's tools return, which it names by their hash.
  bool get hasThumb => name != null && name == hash;
}

/// A sub-agent, a delegated task or background work, as last said.
class ChildItem extends RunItem {
  const ChildItem({
    required this.id,
    required this.kind,
    required this.name,
    required this.state,
    this.title,
    this.agent,
    this.crewmateId,
    this.taskId,
    this.chat,
    this.result,
    this.endedAt,
    super.seq,
    super.at,
    super.parent,
  });

  final String id;

  /// `subagent`, `delegation` or `background`.
  final String kind;
  final String name;

  /// `running`, `waiting`, `done`, `failed`, `cancelled` or `unknown`.
  final String state;
  final String? title;
  final String? agent;

  /// The child's own run, when it has one to open.
  final String? crewmateId;
  final String? taskId;

  /// A delegation inside a chat: the helper's own conversation.
  final String? chat;
  final String? result;
  final int? endedAt;

  bool get alive => state == 'running' || state == 'waiting';
}

/// Something that happened to the run that is not a step.
class NoticeItem extends RunItem {
  const NoticeItem({
    required this.code,
    this.params = const {},
    super.seq,
    super.at,
  });
  final String code;
  final Map<String, String> params;
}

/// The notice codes this build words; any other is ignored.
const knownNotices = {
  'compaction',
  'retry_fallback',
  'session_restarted',
  'dialog_cancelled',
  'mode_next_turn',
};
