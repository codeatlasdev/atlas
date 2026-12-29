/// One document of an agent session (`agent_history` or `agent_tree`) kept up to date.
///
/// With a hostd that has `agent_sessions` the phone names the revision it holds and takes only what
/// changed; an `agent_session` push says when to ask and a slow poll is the net. With an older hostd the
/// whole document is asked for, less and less often while it does not change. Either way a read that
/// fails is kept in [error] beside the last good [data], never swallowed.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/agents/chat/same_json.dart';

/// The hostd capability behind revisions, the push and `agents_overview`.
const agentSessionsCap = 'agent_sessions';

/// The first interval of the poll against an older hostd, and the longest it grows to while nothing changes.
const historyPoll = Duration(seconds: 2);
const historyPollCeiling = Duration(seconds: 16);

/// The poll that remains when the computer pushes changes.
const pushedPoll = Duration(seconds: 30);

/// Items kept in memory of a session that only grows; older ones are read again on request.
const maxKeptItems = 600;

class SessionFeed extends ChangeNotifier {
  SessionFeed({
    required this.mux,
    required this.command,
    required this.pane,
    this.sub,
    this.limit,
  });

  /// The live connection, or null while there is none.
  final Multiplexer? Function() mux;
  final String command;
  final String pane;
  final String? sub;

  /// Items asked for; halved when a reply does not fit one line.
  int? limit;

  /// The document as last read; null until the first good reply.
  Map<String, dynamic>? get data => _data;
  Map<String, dynamic>? _data;

  /// Why the last read failed; null after a good one.
  HostRefusal? get error => _error;
  HostRefusal? _error;

  /// Counts the changes of [data], for whoever caches what it parsed from it.
  int get version => _version;
  int _version = 0;

  /// The computer is still reading the session for the first time.
  bool get reading => _data?['reading'] == true;

  /// The index of the first item held: above 0 there are older ones.
  int get start => (_data?['start'] as num?)?.toInt() ?? 0;

  bool get canLoadOlder =>
      start > 0 && (mux()?.caps.contains(agentSessionsCap) ?? false);

  bool _inFlight = false;
  bool _again = false;
  bool _active = false;
  bool _disposed = false;
  Duration _every = historyPoll;
  Timer? _timer;
  bool _loadingOlder = false;

  /// Poll while the session can still grow.
  void setActive(bool active) {
    if (active == _active) return;
    _active = active;
    _every = historyPoll;
    _arm();
  }

  void _arm() {
    _timer?.cancel();
    _timer = null;
    if (!_active || _disposed) return;
    final pushed = mux()?.caps.contains(agentSessionsCap) ?? false;
    _timer = Timer(pushed && !reading ? pushedPoll : _every, load);
  }

  /// Something says the session changed (a push, a new state, a message sent): read now and often again.
  Future<void> refresh() {
    _every = historyPoll;
    return load();
  }

  Future<void> load() async {
    if (_disposed) return;
    if (_inFlight) {
      _again = true;
      return;
    }
    final link = mux();
    if (link == null || link.isClosed) {
      _arm();
      return;
    }
    _inFlight = true;
    _timer?.cancel();
    try {
      final rev = _data?['rev'];
      final resp = await link.call(command, {
        'pane': pane,
        'limit': ?limit,
        'sub': ?sub,
        // Naming a revision, "" the first time, is what asks for the pushes.
        if (link.caps.contains(agentSessionsCap)) 'rev': rev ?? '',
      });
      if (_disposed) return;
      if (resp['ok'] != true) {
        // Too big for one line: ask for half as many.
        final asked = limit;
        if (resp['code'] == Multiplexer.replyTooLarge &&
            asked != null &&
            asked > 10) {
          limit = asked ~/ 2;
          _again = true;
          return;
        }
        _slower();
        final error = HostRefusal.fromReply(resp, computer: true);
        final changed = _error?.text != error.text;
        _error = error;
        if (changed) notifyListeners();
        return;
      }
      final changed = _apply((resp['data'] as Map).cast<String, dynamic>());
      changed ? _every = historyPoll : _slower();
      final recovered = _error != null;
      _error = null;
      if (changed) _version++;
      if (changed || recovered) notifyListeners();
    } finally {
      _inFlight = false;
      if (_again && !_disposed) {
        _again = false;
        unawaited(load());
      } else {
        _arm();
      }
    }
  }

  void _slower() {
    final next = _every * 2;
    _every = next > historyPollCeiling ? historyPollCeiling : next;
  }

  /// Folds a reply into [data]; false when it brought nothing new.
  bool _apply(Map<String, dynamic> reply) {
    final held = _data;
    if (reply['unchanged'] == true) {
      held?['rev'] = reply['rev'];
      return false;
    }
    final from = (reply['from'] as num?)?.toInt();
    if (held != null && from != null) {
      // The items from index `from` on replace ours from there (a tool's result changes an earlier one).
      final at = from - start;
      var items = <Object?>[
        if (at > 0) ...(held['items'] as List).take(at),
        ...?reply['items'] as List?,
      ];
      var first = at > 0 ? start : from;
      // Older ones the reader asked for are not thrown away by the next change.
      final kept = math.max(maxKeptItems, (held['items'] as List).length);
      if (items.length > kept) {
        first += items.length - kept;
        items = items.sublist(items.length - kept);
      }
      _data = {...held, ...reply, 'items': items, 'start': first};
      return true;
    }
    if (held != null && sameJson(reply, held)) return false;
    _data = reply;
    return true;
  }

  /// The items before the first one held (`before`), put in front.
  Future<void> loadOlder() async {
    final link = mux();
    if (_loadingOlder || link == null || !canLoadOlder) return;
    _loadingOlder = true;
    try {
      final before = start;
      final resp = await link.call(command, {
        'pane': pane,
        'sub': ?sub,
        'limit': 100,
        'before': before,
      });
      final held = _data;
      if (_disposed || held == null || resp['ok'] != true || start != before) {
        return;
      }
      final older = (resp['data'] as Map).cast<String, dynamic>();
      _data = {
        ...held,
        'items': [...?older['items'] as List?, ...?held['items'] as List?],
        'start': older['start'] ?? 0,
        'truncated': older['truncated'] == true,
      };
      _version++;
      notifyListeners();
    } finally {
      _loadingOlder = false;
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _timer?.cancel();
    super.dispose();
  }
}
