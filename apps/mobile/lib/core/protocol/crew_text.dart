/// The reply of a running task as hostd writes it (`crew_text`, `crew_text_since`, hostd's `crew::stream`, R12 #709):
/// parsing a chunk and growing a document from chunks that may repeat, overlap or skip. Pure; the contract tests read
/// the fixtures hostd's own serializer wrote (`test/fixtures/crew_text_*.json`).
///
/// A chunk is placed by `(message_id, offset)`, `offset` counting Unicode scalar values (runes) of the text already sent
/// for that message. A chunk at the held length appends, one below it trims the overlap, one above it is a hole the caller
/// reads back with `crew_text_since`. Text is a live view: when the task settles the task's reply replaces it.
library;

/// The capability a crew server reports in `info.caps` when it pushes `crew_text` and answers `crew_text_since`, and the
/// name a client asks for with `push_wants`.
const streamCap = 'crew_stream';

/// One `crew_text` push.
class TextChunk {
  const TextChunk({
    required this.crewmateId,
    required this.taskId,
    required this.messageId,
    required this.offset,
    required this.text,
    this.afterSeq = 0,
    this.end = false,
    this.truncated = false,
  });

  final String crewmateId;
  final String taskId;
  final String messageId;

  /// Characters of the message sent before this chunk.
  final int offset;
  final String text;

  /// The newest `crew_run` number when it was written: the order against the numbered events.
  final int afterSeq;
  final bool end;
  final bool truncated;

  /// The chunk in [j], or null when it is not one: never throws on what a newer hostd sends.
  static TextChunk? tryParse(Object? j) {
    if (j is! Map) return null;
    final task = j['task_id'];
    final message = j['message_id'];
    final offset = j['offset'];
    final text = j['text'];
    if (task is! String ||
        message is! String ||
        offset is! num ||
        text is! String) {
      return null;
    }
    return TextChunk(
      crewmateId: j['crewmate_id'] as String? ?? '',
      taskId: task,
      messageId: message,
      offset: offset.toInt(),
      text: text,
      afterSeq: (j['after_seq'] as num?)?.toInt() ?? 0,
      end: j['end'] == true,
      truncated: j['truncated'] == true,
    );
  }
}

/// One message of a task's reply as far as it was heard.
class TextMessage {
  const TextMessage({
    required this.id,
    required this.text,
    required this.chars,
    required this.ended,
    required this.truncated,
  });

  final String id;
  final String text;

  /// Characters of [text]: what the next chunk's `offset` is.
  final int chars;
  final bool ended;
  final bool truncated;
}

/// What the phone holds of one running task's reply. Immutable: [apply] returns the next state.
class TaskText {
  const TaskText([this.messages = const []]);

  final List<TextMessage> messages;

  /// What the thread shows while the reply is written: the newest message so far, null before any.
  String? get live {
    if (messages.isEmpty || messages.last.text.isEmpty) return null;
    return messages.last.text;
  }

  /// Where to read from when a chunk left a hole: how many characters of [messageId] are held.
  int heldOf(String messageId) {
    for (final m in messages) {
      if (m.id == messageId) return m.chars;
    }
    return 0;
  }

  static int _chars(String s) => s.runes.length;
  static String _skip(String s, int n) => String.fromCharCodes(s.runes.skip(n));

  /// [chunk] applied. `gap`: it starts after what is held (a push was lost, or the phone opened while the reply was
  /// written): the state is as it was and the caller reads `crew_text_since` from `(chunk.messageId, heldOf)`. A chunk
  /// already held changes nothing and returns this same state.
  ({TaskText state, bool gap}) apply(TextChunk chunk) {
    final i = messages.indexWhere((m) => m.id == chunk.messageId);
    if (i < 0) {
      if (chunk.offset != 0) return (state: this, gap: true);
      return (
        state: TaskText([
          ...messages,
          TextMessage(
            id: chunk.messageId,
            text: chunk.text,
            chars: _chars(chunk.text),
            ended: chunk.end,
            truncated: chunk.truncated,
          ),
        ]),
        gap: false,
      );
    }
    final held = messages[i];
    if (chunk.offset > held.chars) return (state: this, gap: true);
    final fresh = chunk.offset < held.chars
        ? _skip(chunk.text, held.chars - chunk.offset)
        : chunk.text;
    final ended = held.ended || chunk.end;
    final truncated = held.truncated || chunk.truncated;
    if (fresh.isEmpty && ended == held.ended && truncated == held.truncated) {
      return (state: this, gap: false);
    }
    final next = TextMessage(
      id: held.id,
      text: held.text + fresh,
      chars: held.chars + _chars(fresh),
      ended: ended,
      truncated: truncated,
    );
    return (
      state: TaskText([
        for (var j = 0; j < messages.length; j++) j == i ? next : messages[j],
      ]),
      gap: false,
    );
  }

  /// The state after a `crew_text_since` reply: each message applied as a chunk at its `start`. Null for a settled task
  /// (the task holds the reply). A message that starts after what is held and that this state has never seen cannot be
  /// placed and is left out (the next reply names it from 0).
  TaskText? applySince(Map<String, dynamic> reply) {
    if (reply['settled'] == true) return null;
    var s = this;
    for (final m in (reply['messages'] as List?) ?? const []) {
      if (m is! Map) continue;
      final id = m['message_id'];
      final text = m['text'];
      final start = m['start'];
      if (id is! String || text is! String || start is! num) continue;
      s = s
          .apply(
            TextChunk(
              crewmateId: '',
              taskId: '',
              messageId: id,
              offset: start.toInt(),
              text: text,
              end: m['ended'] == true,
              truncated: m['truncated'] == true,
            ),
          )
          .state;
    }
    return s;
  }
}
