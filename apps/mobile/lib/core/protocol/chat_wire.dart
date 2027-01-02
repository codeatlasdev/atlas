/// A chat of the computer as the phone reads it: `chat_open`'s view, the `chat_run` / `chat_text` lines (the same
/// events as a crewmate's run, so they fold into the same [RunState]) and the cards that wait for the person.
/// Pure Dart.
library;

import 'package:atlas_mobile/core/protocol/crew_run.dart';

/// hostd has one list and one chat for every agent.
const oneAgentCap = 'one_agent';

/// What a connection asks for with `push_wants` to be pushed the chats.
const chatPushCap = 'chat_run';

/// What the engine of a chat can do.
class ChatCapabilities {
  const ChatCapabilities({
    this.steer = false,
    this.images = false,
    this.models = false,
    this.effort = false,
    this.modes = false,
    this.tell = false,
  });
  final bool steer;
  final bool images;
  final bool models;
  final bool effort;
  final bool modes;

  /// A running helper can be written to (`chat_tell`).
  final bool tell;

  factory ChatCapabilities.fromJson(Map<String, dynamic> j) => ChatCapabilities(
    steer: j['steer'] == true,
    images: j['images'] == true,
    models: j['models'] == true,
    effort: j['effort'] == true,
    modes: j['modes'] == true,
    tell: j['helpers'] == 'direct',
  );
}

class ModelChoice {
  const ModelChoice(this.id, this.label, this.efforts, {this.resolved});
  final String id;
  final String label;
  final List<String> efforts;

  /// The model the entry runs, where the engine says: an engine may report its model by this name.
  final String? resolved;
}

class ChatOptions {
  const ChatOptions({
    this.models = const [],
    this.efforts = const [],
    this.modes = const [],
    this.model,
    this.effort,
    this.mode,
  });
  final List<ModelChoice> models;
  final List<String> efforts;
  final List<String> modes;
  final String? model;
  final String? effort;
  final String? mode;

  /// The efforts of the model in use, else the engine's.
  List<String> get effortsNow {
    final now = modelNow?.efforts ?? const [];
    return now.isNotEmpty ? now : efforts;
  }

  /// The entry of the list that runs.
  ModelChoice? get modelNow {
    ModelChoice? by(bool Function(ModelChoice) is_) =>
        models.where(is_).firstOrNull;
    return by((m) => m.id == model) ??
        by((m) => m.resolved == model && m.id != 'default') ??
        by((m) => m.resolved == model);
  }

  factory ChatOptions.fromJson(Map<String, dynamic> j) => ChatOptions(
    models: [
      for (final m in (j['models'] as List?) ?? const [])
        if (m is Map)
          ModelChoice('${m['id']}', '${m['label'] ?? m['id']}', [
            for (final e in (m['efforts'] as List?) ?? const []) '$e',
          ], resolved: m['resolved'] as String?),
    ],
    efforts: [for (final e in (j['efforts'] as List?) ?? const []) '$e'],
    modes: [for (final e in (j['modes'] as List?) ?? const []) '$e'],
    model: j['model'] as String?,
    effort: j['effort'] as String?,
    mode: j['mode'] as String?,
  );
}

class QueuedMessage {
  const QueuedMessage(
    this.clientId,
    this.text, {
    this.pictures = 0,
    this.going = false,
  });
  final String clientId;
  final String text;
  final int pictures;

  /// Given to the running turn, which has not read it yet: it reaches the agent at its next step.
  final bool going;
}

class ChatQueue {
  const ChatQueue({this.items = const [], this.paused = false});
  final List<QueuedMessage> items;

  /// A turn failed or was stopped: nothing goes until the person says so.
  final bool paused;

  factory ChatQueue.fromJson(Map<String, dynamic> j) {
    final going = {
      for (final s in (j['steering'] as List?) ?? const [])
        s is Map ? '${s['client_id']}' : '$s',
    };
    return ChatQueue(
      paused: j['paused'] == true,
      items: [
        for (final i in (j['items'] as List?) ?? const [])
          if (i is Map)
            QueuedMessage(
              '${i['client_id']}',
              i['text'] as String? ?? '',
              pictures: (i['images'] as List?)?.length ?? 0,
              going: going.contains('${i['client_id']}'),
            ),
      ],
    );
  }
}

class AskQuestion {
  const AskQuestion({
    required this.id,
    required this.question,
    this.header,
    this.options = const [],
    this.multi = false,
    this.secret = false,
  });
  final String id;
  final String question;
  final String? header;

  /// (what is answered, what is shown, what it means).
  final List<(String, String, String?)> options;
  final bool multi;
  final bool secret;

  factory AskQuestion.fromJson(Map<dynamic, dynamic> q) => AskQuestion(
    id: '${q['id'] ?? q['question']}',
    question: '${q['question'] ?? q['header'] ?? ''}',
    header: q['header'] as String?,
    multi: q['multi'] == true,
    secret: q['secret'] == true,
    options: [
      for (final o in (q['options'] as List?) ?? const [])
        if (o is Map)
          (
            '${o['label'] ?? o['id'] ?? ''}',
            '${o['label'] ?? o['title'] ?? o['id'] ?? ''}',
            o['description'] as String?,
          )
        else
          ('$o', '$o', null),
    ],
  );
}

/// A card the engine waits on.
class ChatAsk {
  const ChatAsk({
    required this.id,
    required this.question,
    this.tool = '',
    this.title,
    this.input,
    this.questions = const [],
    this.always = false,
    this.rules = const [],
  });
  final String id;

  /// A question (else the approval of a call).
  final bool question;
  final String tool;
  final String? title;

  /// Absent when this phone may not approve: the call is then only named.
  final Map<String, dynamic>? input;
  final List<AskQuestion> questions;
  final bool always;
  final List<String> rules;

  factory ChatAsk.fromJson(Map<String, dynamic> j) => ChatAsk(
    id: j['id'] as String? ?? '',
    question: j['kind'] == 'question',
    tool: j['tool'] as String? ?? '',
    title: j['title'] as String?,
    input: (j['input'] as Map?)?.cast<String, dynamic>(),
    questions: [
      for (final q in (j['questions'] as List?) ?? const [])
        if (q is Map) AskQuestion.fromJson(q),
    ],
    always: j['always'] == true,
    rules: [for (final r in (j['rules'] as List?) ?? const []) '$r'],
  );
}

/// The name, look and instructions a chat was given.
class ChatProfile {
  const ChatProfile({this.name, this.look, this.instructions});
  final String? name;
  final Map<String, dynamic>? look;
  final String? instructions;

  factory ChatProfile.fromJson(Map<String, dynamic>? j) => ChatProfile(
    name: j?['name'] as String?,
    look: (j?['look'] as Map?)?.cast<String, dynamic>(),
    instructions: j?['instructions'] as String?,
  );
}

/// What the person said, once the computer has it.
class Said {
  const Said(
    this.clientId,
    this.text, {
    this.steer = false,
    this.pictures = const [],
    this.from,
  });

  /// The agent that wrote it; null: the person.
  final String? from;
  final String clientId;
  final String text;
  final bool steer;
  final List<String> pictures;
}

/// The notice a message said into a running turn becomes, among the steps it interrupted.
const saidNotice = 'said';

/// One turn: what was asked and what the agent did about it.
class ChatTurn {
  ChatTurn(this.id, {this.startedAt = 0});
  final String id;
  Said? prompt;
  RunState run = const RunState();

  /// The messages being written, by id, until the event that settles each.
  final live = <String, String>{};
  int startedAt;
  int endedAt = 0;

  /// `done`, `failed`, `cancelled` once said; null before.
  String? ended;
}

/// The record of one chat, built from its lines in order.
class ChatThreadState {
  int gen = 0;
  int seq = 0;
  final turns = <ChatTurn>[];
  final asks = <String, ChatAsk>{};

  /// Cards somebody else answered while this phone watched, by request: who or where.
  final answered = <String, String>{};
  ChatQueue queue = const ChatQueue();
  ChatOptions options = const ChatOptions();

  /// `client_id` → `accepted` | `read` | `not_sent` | `unknown`.
  final sends = <String, String>{};
  final _byId = <String, ChatTurn>{};

  /// Counts changes, for whoever caches what it drew.
  int version = 0;

  void view(Map<String, dynamic> v) {
    queue = ChatQueue.fromJson(
      (v['queue'] as Map?)?.cast<String, dynamic>() ?? const {},
    );
    options = ChatOptions.fromJson(
      (v['options'] as Map?)?.cast<String, dynamic>() ?? const {},
    );
    asks
      ..clear()
      ..addAll({
        for (final a in (v['asks'] as List?) ?? const [])
          (a as Map)['id'] as String: ChatAsk.fromJson(a.cast()),
      });
    version++;
  }

  void reset() {
    gen = 0;
    seq = 0;
    turns.clear();
    _byId.clear();
    version++;
  }

  ChatTurn _turn(String id, int at) => _byId[id] ??= () {
    final t = ChatTurn(id, startedAt: at);
    turns.add(t);
    return t;
  }();

  /// What the person said: the turn's prompt, else a line inside it.
  void _said(Map<String, dynamic> line, Map prompt, String turnId, int at) {
    final said = Said(
      '${prompt['client_id'] ?? ''}',
      prompt['text'] as String? ?? '',
      steer: prompt['steer'] == true,
      from: (prompt['from'] as Map?)?['name'] as String?,
      pictures: [
        for (final p in (line['pictures'] as List?) ?? const [])
          if (p is Map && p['hash'] != null) '${p['hash']}',
      ],
    );
    final t = _turn(turnId, at);
    if (t.prompt == null && !said.steer && t.run.items.isEmpty) {
      t.prompt = said;
    } else {
      t.run = t.run.copyWith(
        items: [
          ...t.run.items,
          NoticeItem(
            code: saidNotice,
            params: {
              'id': said.clientId,
              'text': said.text,
              if (said.from case final from?) 'from': from,
            },
            seq: t.run.seq,
            at: at,
          ),
        ],
        rich: true,
      );
    }
  }

  /// [line] applied. False when lines are missing before it: the caller reads `chat_since` from [seq].
  bool apply(Map<String, dynamic> line) {
    if (line['ev'] == 'chat_text') return _text(line);
    final n = (line['seq'] as num?)?.toInt();
    final g = (line['gen'] as num?)?.toInt() ?? 0;
    if (n == null) return true;
    if (g > gen && gen != 0) {
      // Numbered again: what is held may not be what the record holds.
      return false;
    }
    if (g == gen && n <= seq) return true;
    if (seq != 0 && n != seq + 1) return false;
    gen = g;
    seq = n;
    version++;
    final at = ((line['ts'] as num?)?.toInt() ?? 0) * 1000;
    // A delegation's line names the helper's conversation beside the event.
    final event = {
      ...?(line['event'] as Map?)?.cast<String, dynamic>(),
      if (line['chat'] != null) 'chat': line['chat'],
    };
    final type = event['type'];
    final turnId = line['turn'] as String? ?? '';
    if (line['prompt'] case final Map prompt) _said(line, prompt, turnId, at);
    final ask = line['ask'];
    if (ask is Map) {
      final card = ChatAsk.fromJson(ask.cast());
      asks[card.id] = card;
    }
    if (type == 'approval_resolved') {
      final req = '${event['req']}';
      if (asks.remove(req) != null) {
        answered[req] = '${event['by'] ?? event['source'] ?? ''}';
      }
    }
    if (type == 'notice') {
      switch (event['code']) {
        case 'queue':
          queue = ChatQueue.fromJson(
            (line['queue'] as Map?)?.cast<String, dynamic>() ?? const {},
          );
          return true;
        case 'options':
          options = ChatOptions.fromJson(
            (line['options'] as Map?)?.cast<String, dynamic>() ?? const {},
          );
          return true;
        case 'message':
          final p = (event['params'] as Map?) ?? const {};
          sends['${p['id']}'] = '${p['state']}';
          return true;
      }
    }
    final parsed = RunEvent.fromJson(event);
    if (parsed is RunUnknown) return true;
    // A phase of no turn (a card, a queue) makes none.
    if (turnId.isEmpty) return true;
    final t = _turn(turnId, at);
    if (t.startedAt == 0) t.startedAt = at;
    t.run = t.run
        .apply(
          RunLine(
            crewmateId: '',
            taskId: turnId,
            seq: t.run.seq + 1,
            ts: at,
            event: parsed,
          ),
        )
        .state;
    if (parsed is RunMessage) t.live.remove(parsed.id);
    if (parsed is RunPhaseChanged &&
        const {'done', 'failed', 'cancelled'}.contains(parsed.phase)) {
      t
        ..ended = parsed.phase
        ..endedAt = at
        ..live.clear();
    }
    return true;
  }

  /// A piece of a message being written: `offset` counts code points already sent.
  bool _text(Map<String, dynamic> line) {
    final id = line['message_id'] as String? ?? '';
    final t = _turn(line['turn'] as String? ?? '', 0);
    if (t.run.items.any((i) => i is MessageItem && i.id == id)) return true;
    final held = (t.live[id] ?? '').runes;
    final offset = (line['offset'] as num?)?.toInt() ?? 0;
    if (offset > held.length) return false;
    t.live[id] =
        String.fromCharCodes(held.take(offset)) +
        (line['text'] as String? ?? '');
    version++;
    return true;
  }
}
