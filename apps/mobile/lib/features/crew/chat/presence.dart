/// Who has a crewmate's chat open and who is typing in it (`crew_presence` of hostd, #1316), as the phone reads it, and the
/// controller that says this phone's chat is open. hostd keeps it per connection and pushes the changes: it ends with the
/// connection, and a chat that stops repeating itself is dropped after a few seconds.
library;

import 'dart:async';

import 'package:atlas_mobile/core/protocol/crew_author.dart';

/// One person in a chat.
class Here {
  const Here({
    required this.id,
    required this.name,
    required this.device,
    required this.typing,
  });

  final String id;
  final String name;
  final AnswerDevice device;
  final bool typing;

  static List<Here> parseList(Object? raw) => [
    if (raw is List)
      for (final p in raw)
        if (p is Map && p['id'] is String && p['name'] is String)
          Here(
            id: p['id'] as String,
            name: p['name'] as String,
            device: p['device'] == 'phone'
                ? AnswerDevice.phone
                : AnswerDevice.desktop,
            typing: p['typing'] == true,
          ),
  ];
}

/// The people of a `crew_presence` push about [crewmateId]'s chat; null for any other event or another crewmate.
List<Here>? presencePush(Map<String, dynamic> ev, String crewmateId) =>
    ev['ev'] == 'crew_presence' && ev['crewmate_id'] == crewmateId
    ? Here.parseList(ev['people'])
    : null;

/// The people besides [me].
List<Here> othersOf(List<Here> here, String me) => [
  for (final h in here)
    if (h.id != me) h,
];

/// How long after the last keystroke the person still counts as typing.
const typingHold = Duration(seconds: 4);

/// The least time between two "typing" messages for one stretch of typing.
const typingEvery = Duration(seconds: 1);

/// Keeps this phone's chat of [crewmateId] known to hostd: says it now, repeats it every `heartbeat_s`, says "typing" as the
/// person types and "gone" when the chat closes. [call] sends a `crew_presence_set` and returns its reply (`data`), or throws.
class ChatPresence {
  ChatPresence({
    required this.crewmateId,
    required this.call,
    required this.onPeople,
    this.beat = const Duration(seconds: 8),
    this.clock = DateTime.now,
  });

  final String crewmateId;
  final Future<Map<String, dynamic>> Function(Map<String, dynamic> args) call;
  final void Function(List<Here> people) onPeople;
  Duration beat;

  /// The time, for "typing" to end by itself; a test moves it.
  final DateTime Function() clock;
  Timer? _timer;
  DateTime? _typedAt;
  bool _open = false;
  bool _unsupported = false;

  /// The chat is open: tell hostd now and every [beat].
  void open() {
    if (_open || _unsupported) return;
    _open = true;
    unawaited(_say());
  }

  /// A keystroke: hostd shows "typing" for a few seconds, so it is repeated while the person goes on.
  void typing() {
    final t = clock();
    final last = _typedAt;
    if (!_open || (last != null && t.difference(last) < typingEvery)) return;
    _typedAt = t;
    unawaited(_say());
  }

  /// The box was emptied or sent: typing is over now, not in a few seconds.
  void stoppedTyping() {
    if (!_open || _typedAt == null) return;
    _typedAt = null;
    unawaited(_say());
  }

  void close() {
    _timer?.cancel();
    _timer = null;
    if (!_open) return;
    _open = false;
    if (_unsupported) return;
    unawaited(call({'crewmate_id': null}).then((_) {}, onError: (_) {}));
  }

  bool get _typing =>
      _typedAt != null && clock().difference(_typedAt!) < typingHold;

  Future<void> _say() async {
    try {
      final r = await call({'crewmate_id': crewmateId, 'typing': _typing});
      if (!_open) return;
      onPeople(Here.parseList(r['people']));
      final s = r['heartbeat_s'];
      if (_timer == null) {
        if (s is num && s > 0) beat = Duration(seconds: s.toInt());
        _timer = Timer.periodic(beat, (_) => unawaited(_say()));
      }
    } on Object catch (e) {
      // A server from before presence: never asked again. Any other failure is a courtesy lost, not an error to show.
      final text = '$e';
      if (text.contains('unknown variant') &&
          text.contains('`crew_presence_set`')) {
        _unsupported = true;
      }
    }
  }
}
