// The thread after a reconnection: every line once, whether the computer is the same hostd or a new one.
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';

import 'fake_transport.dart';

/// Loads [feed] on [link] and answers that read with [data].
Future<void> _read(
  SessionFeed feed,
  FakeTransport link,
  Map<String, Object?> data,
) async {
  final load = feed.load();
  await Future<void>.delayed(Duration.zero);
  final id = (jsonDecode(link.sentLines.last) as Map)['id'];
  link.injectLine(jsonEncode({'id': id, 'ok': true, 'data': data}));
  await load;
}

void main() {
  test('a new link adds only what the phone did not have', () async {
    var link = FakeTransport();
    var mux = Multiplexer(link)..caps = {agentSessionsCap};
    final feed = SessionFeed(
      mux: () => mux,
      command: 'agent_history',
      pane: 'p',
    );
    addTearDown(feed.dispose);
    await _read(feed, link, {
      'rev': 'a.2',
      'start': 0,
      'items': ['one', 'two'],
    });

    Future<void> reconnect() async {
      await mux.close();
      link = FakeTransport();
      mux = Multiplexer(link)..caps = {agentSessionsCap};
    }

    // The same hostd: what changed since the revision the phone names.
    await reconnect();
    await _read(feed, link, {
      'rev': 'a.3',
      'from': 1,
      'items': ['two', 'three'],
    });
    expect((jsonDecode(link.sentLines.last) as Map)['args']['rev'], 'a.2');
    expect(feed.data!['items'], ['one', 'two', 'three']);

    // A restarted one does not know that revision: the whole document, in place of the old.
    await reconnect();
    await _read(feed, link, {
      'rev': 'b.1',
      'start': 0,
      'items': ['one', 'two', 'three', 'four'],
    });
    expect(feed.data!['items'], ['one', 'two', 'three', 'four']);
    await mux.close();
  });
}
