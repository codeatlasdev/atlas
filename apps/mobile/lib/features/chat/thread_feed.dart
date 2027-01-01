/// One chat of a computer followed live: `chat_open` for what it is, `chat_since` for what was said, then the
/// `chat_run` / `chat_text` pushes. A line that skips, a new link and the app coming back read what is missing.
library;

import 'dart:async';

import 'package:flutter/foundation.dart';

import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

class ChatFeed extends ChangeNotifier {
  ChatFeed(this.conversation, this.mux);
  final String conversation;

  /// The live link, or null while there is none.
  final Multiplexer? Function() mux;

  var state = ChatThreadState();

  /// `chat_open`'s view; null until the first good reply.
  Map<String, dynamic>? view;

  /// Why the last read failed; null after a good one.
  HostRefusal? error;

  /// A terminal has the session.
  bool released = false;

  /// The computer holds earlier events than these.
  bool more = false;

  /// The `seq` of the oldest line held.
  int get firstSeq => _firstSeq;

  /// The lines held, oldest first: older pages are put in front and the thread is built again.
  var _lines = <Map<String, dynamic>>[];
  int _firstSeq = 0;
  bool _reading = false;
  bool _again = false;
  bool _older = false;
  bool _disposed = false;

  bool get loaded => view != null;

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  /// Reads what this phone does not have yet.
  Future<void> load() async {
    if (_reading) {
      _again = true;
      return;
    }
    final link = mux();
    if (link == null || link.isClosed || _disposed) return;
    _reading = true;
    try {
      // The lines first, the view after: what waits and what is queued are then the newest there is.
      final since = await link.call('chat_since', {
        'conversation': conversation,
        if (state.seq > 0) ...{'gen': state.gen, 'seq': state.seq},
      });
      if (_disposed) return;
      if (since['ok'] != true) return _fail(since);
      // `peek`: reading a chat a terminal holds must not take it back.
      final opened = await link.call('chat_open', {
        'conversation': conversation,
        'peek': true,
      });
      if (_disposed) return;
      if (opened['ok'] != true) return _fail(opened);
      view = (opened['data'] as Map).cast<String, dynamic>();
      released = view!['released'] == true;
      final data = (since['data'] as Map).cast<String, dynamic>();
      final gen = (data['gen'] as num?)?.toInt() ?? 0;
      final events = [
        for (final e in (data['events'] as List?) ?? const [])
          (e as Map).cast<String, dynamic>(),
      ];
      final first = (data['first_seq'] as num?)?.toInt() ?? 0;
      // Another numbering, or more happened than one reply holds: what is held no longer joins on.
      final restart =
          state.seq == 0 ||
          gen != state.gen ||
          (data['more'] == true && first > state.seq + 1);
      if (restart) {
        _lines = events;
        _firstSeq = first;
        more = data['more'] == true;
        _rebuild();
      } else {
        for (final line in events) {
          _lines.add(line);
          state.apply(line);
        }
      }
      state.view(view!);
      error = null;
      _changed();
    } finally {
      _reading = false;
      if (_again && !_disposed) {
        _again = false;
        unawaited(load());
      }
    }
  }

  void _fail(Map<String, dynamic> reply) {
    // A link that went away is not the chat's fault: the next one reads again.
    if (reply['lost'] == true) return;
    error = HostRefusal.fromReply(reply, computer: true);
    _changed();
  }

  void _rebuild() {
    final next = ChatThreadState();
    for (final line in _lines) {
      next.apply(line);
    }
    next
      ..version = state.version + 1
      ..answered.addAll(state.answered);
    state = next;
  }

  /// A push of this conversation.
  void push(Map<String, dynamic> line) {
    if (_disposed || !loaded) return;
    if (_reading) {
      _again = true;
      return;
    }
    if (state.apply(line)) {
      _lines.add(line);
      _changed();
    } else {
      // Numbered again: everything is read over.
      if (((line['gen'] as num?)?.toInt() ?? 0) > state.gen) state.seq = 0;
      unawaited(load());
    }
  }

  Future<void> loadOlder() async {
    final link = mux();
    if (_older || link == null || !more || _firstSeq <= 0) return;
    _older = true;
    try {
      final before = _firstSeq;
      final reply = await link.call('chat_since', {
        'conversation': conversation,
        'gen': state.gen,
        'before': before,
      });
      if (_disposed || reply['ok'] != true || before != _firstSeq) return;
      final data = (reply['data'] as Map).cast<String, dynamic>();
      final events = [
        for (final e in (data['events'] as List?) ?? const [])
          (e as Map).cast<String, dynamic>(),
      ];
      more = data['more'] == true && events.isNotEmpty;
      _firstSeq = (data['first_seq'] as num?)?.toInt() ?? _firstSeq;
      _lines = [...events, ..._lines];
      // Queue, options and cards are the present's: kept over the replay of the past.
      final queue = state.queue, options = state.options;
      final asks = {...state.asks};
      _rebuild();
      state
        ..queue = queue
        ..options = options
        ..asks.clear()
        ..asks.addAll(asks);
      _changed();
    } finally {
      _older = false;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
