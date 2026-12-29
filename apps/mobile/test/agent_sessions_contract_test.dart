/// The `agent_sessions` replies as hostd writes them (`testdata/hostd/agent_sessions`, produced by its own
/// tests), read by the phone's real code.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show Locale;

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/agent_history.dart';
import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/protocol/host_refusal_text.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';

Map<String, dynamic> _fixture(String name) => jsonDecode(
  File('../../testdata/hostd/agent_sessions/$name.json').readAsStringSync(),
) as Map<String, dynamic>;

/// Answers each call with the next reply of [replies] and keeps what was asked.
class _Hostd implements Transport {
  _Hostd(this.replies);
  final List<Map<String, dynamic>> replies;
  final asked = <Map<String, dynamic>>[];
  final _lines = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    asked.add((req['args'] as Map).cast<String, dynamic>());
    final reply = replies.removeAt(0);
    // Error fixtures are whole replies; the others are the `data` of one.
    final whole = reply.containsKey('ok')
        ? {...reply, 'id': req['id']}
        : {'id': req['id'], 'ok': true, 'data': reply};
    scheduleMicrotask(() => _lines.add(jsonEncode(whole)));
  }

  @override
  Future<void> close() => _lines.close();
}

(SessionFeed, _Hostd) _feed(List<String> replies) {
  final hostd = _Hostd([for (final r in replies) _fixture(r)]);
  final mux = Multiplexer(hostd)..caps = {agentSessionsCap};
  addTearDown(mux.close);
  final feed = SessionFeed(
    mux: () => mux,
    command: 'agent_history',
    pane: 'p1',
    limit: 200,
  );
  addTearDown(feed.dispose);
  return (feed, hostd);
}

void main() {
  test('a first read, a delta over it and an unchanged one', () async {
    final (feed, hostd) = _feed([
      'history_first',
      'history_delta',
      'history_unchanged',
    ]);
    await feed.load();
    expect(hostd.asked.last['rev'], '', reason: 'asks for the pushes');
    await feed.load();
    expect(hostd.asked.last['rev'], 'rev-1');
    final history = AgentHistory.fromJson(feed.data!);
    expect(history.items, hasLength(4));
    expect((history.items[2] as ToolItem).status, 'ok');
    expect((history.items.last as AssistantItem).text, 'done');
    expect(history.title, 'Fix the sheet');
    expect(
      history.subagents.single.name,
      'Scout',
      reason: 'kept by a delta without it',
    );
    final version = feed.version;
    await feed.load();
    expect(feed.version, version);
    expect(feed.error, isNull);
  });

  test('older items go in front of the ones held', () async {
    final (feed, hostd) = _feed(['history_older']);
    // As after a first reply that started at item 2.
    hostd.replies.insert(0, {
      ..._fixture('history_first'),
      'items': (_fixture('history_first')['items'] as List).sublist(2),
      'start': 2,
    });
    await feed.load();
    expect(feed.canLoadOlder, isTrue);
    await feed.loadOlder();
    expect(hostd.asked.last['before'], 2);
    expect(feed.start, 1);
    expect(AgentHistory.fromJson(feed.data!).items, hasLength(2));
  });

  for (final name in ['error_session_missing', 'error_sub_missing']) {
    test('$name is said in the app\'s words and asked again later', () async {
      final (feed, _) = _feed([name]);
      await feed.load();
      expect(feed.data, isNull);
      final error = feed.error as HostRefusal;
      expect(
        hostRefusalText(
          lookupAppLocalizations(const Locale('en')),
          error,
          where: 'Mac',
        ),
        'The session file of this agent is no longer on the computer.',
      );
    });
  }

  test('the tree and the push', () {
    final tree = AgentTree.fromJson(_fixture('tree'));
    expect(tree.node('')!.now, 'task');
    expect(tree.node('Scout'), isNotNull);
    final push = _fixture('push');
    expect((push['ev'], push['pane']), ('agent_session', 'p1'));
  });

  test('the overview becomes a row', () {
    final data = _fixture('overview');
    final rows = agentRows(
      const MacDevice(nodeId: 'n', name: 'Mac'),
      statuses: const {},
      approvals: const {},
      projects: const [],
      overview: Overview({
        for (final a in data['agents'] as List)
          (a as Map)['pane'] as String: a.cast<String, dynamic>(),
      }, data['rev'] as String),
    );
    final row = rows.single;
    expect(
      (row.title, row.project, row.now),
      ('Fix the sheet', 'shop', 'task'),
    );
    expect(row.group, AgentGroup.working);
    expect(row.helpers.running, 1);
  });
}
