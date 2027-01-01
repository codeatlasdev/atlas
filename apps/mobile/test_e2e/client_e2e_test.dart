// The phone's real client against a real `atlas hostd` over its native iroh crate, on this computer. Run by
// `bun run mobile:client` (scripts/mobile-client-e2e.ts), which is the computer's side. Each figure printed is
// the time until the phone's own providers show it.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/pair_info.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/frb_transport.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/src/rust/frb_generated.dart';

const _control = String.fromEnvironment('CONTROL');
const _native = String.fromEnvironment('NATIVE_LIB');
const _runs = int.fromEnvironment('RUNS', defaultValue: 20);

/// The phone's identity: any 32 bytes.
final _key = 'a1' * 32;

class _Storage extends MacStorage {
  _Storage(this.device) : super(storage: null);
  final MacDevice device;
  @override
  Future<List<MacDevice>> loadDevices() async => [device];
  @override
  Future<String?> loadSecretKey() async => _key;
}

Future<Map<String, dynamic>> _do(String what, [Map<String, String>? q]) async {
  final uri = Uri.parse('$_control$what').replace(queryParameters: q);
  final reply = await (await HttpClient().getUrl(uri)).close();
  final body = await reply.transform(utf8.decoder).join();
  if (reply.statusCode != 200) fail('$what: $body');
  return (jsonDecode(body) as Map).cast();
}

Future<String> _chat([String? say]) async =>
    (await _do('chat', {'say': ?say}))['id'] as String;

/// A phone: the app's providers, dialling through the native crate.
class _Phone {
  _Phone(this.device)
    : c = ProviderContainer(
        overrides: [
          macStorageProvider.overrideWithValue(_Storage(device)),
          transportFactoryProvider.overrideWithValue(
            (d, key) => FrbTransport.connect(
              secretKeyHex: key,
              nodeId: d.nodeId,
              addrs: d.addrs,
              relay: d.relay,
            ),
          ),
        ],
      ) {
    _sub = c.listen(computerAgentsProvider(device), (_, _) {});
  }
  final MacDevice device;
  final ProviderContainer c;
  late final ProviderSubscription<ComputerAgents> _sub;

  ComputerAgents get list => _sub.read();
  AgentRow? row(String chat) =>
      list.rows.where((r) => r.pane == 'chat:$chat').firstOrNull;
  ConnectionNotifier get link =>
      c.read(connectionNotifierProvider(device).notifier);
  Multiplexer? get mux => c.read(connectionNotifierProvider(device)).value;

  void dispose() => c.dispose();
}

/// Milliseconds from [from] until [done], asked every 2 ms.
Future<int> _until(
  String what,
  Stopwatch from,
  bool Function() done, {
  Duration limit = const Duration(seconds: 20),
  Object? Function()? seen,
}) async {
  while (!done()) {
    if (from.elapsed > limit) {
      fail('$what: not in ${limit.inSeconds} s ${seen?.call() ?? ''}');
    }
    await Future<void>.delayed(const Duration(milliseconds: 2));
  }
  return from.elapsedMilliseconds;
}

final _report = <String>[];

void _figure(String what, List<int> ms) {
  final sorted = [...ms]..sort();
  final line =
      '$what: p50 ${sorted[sorted.length ~/ 2]} ms, worst ${sorted.last} ms (${ms.length} runs)';
  _report.add(line);
  // The run's result.
  // ignore: avoid_print
  print('MEASURED $line');
}

late MacDevice _device;
late String _idle, _working, _asking;

Future<void> _threeChats() async {
  final phone = _Phone(_device);
  addTearDown(phone.dispose);
  await _until(
    'idle, _working and waiting chats',
    Stopwatch()..start(),
    () =>
        phone.row(_working)?.group == AgentGroup.working &&
        phone.row(_asking)?.group == AgentGroup.needsYou &&
        phone.row(_idle) != null &&
        phone.row(_idle)!.group != AgentGroup.working,
    limit: const Duration(seconds: 20),
    seen: () => [
      'want $_working $_asking',
      phone.c.read(agentsOverviewProvider(_device))?.agents.values.toList(),
      phone.c
          .read(agentStatusMapNotifierProvider(_device))
          .value
          ?.map((k, v) => MapEntry(k, v.state)),
    ],
  );
  expect(phone.list.rows.map((r) => r.kind).toSet(), {AgentKind.chat});
}

Future<void> _connect() async {
  final ms = <int>[];
  for (var i = 0; i < _runs; i++) {
    final from = Stopwatch()..start();
    final phone = _Phone(_device);
    ms.add(
      await _until(
        'list',
        from,
        () => phone.row(_idle) != null && phone.row(_asking) != null,
      ),
    );
    phone.dispose();
  }
  _figure('connect -> list', ms);
}

Future<void> _changes() async {
  final phone = _Phone(_device);
  addTearDown(phone.dispose);
  await _until('list', Stopwatch()..start(), () => phone.row(_idle) != null);
  final appears = <int>[];
  final starts = <int>[];
  final stops = <int>[];
  for (var i = 0; i < _runs; i++) {
    var from = Stopwatch()..start();
    final chat = await _chat('say done');
    appears.add(await _until('new row', from, () => phone.row(chat) != null));
    await _until(
      'quiet',
      from,
      () => phone.row(chat)!.group != AgentGroup.working,
    );
    from = Stopwatch()..start();
    await _do('say', {'chat': chat, 'text': 'WAIT'});
    starts.add(
      await _until(
        'working',
        from,
        () => phone.row(chat)!.group == AgentGroup.working,
      ),
    );
    from = Stopwatch()..start();
    await _do('interrupt', {'chat': chat});
    stops.add(
      await _until(
        'stopped',
        from,
        () => phone.row(chat)!.group != AgentGroup.working,
      ),
    );
  }
  _figure('new agent on the computer -> row', appears);
  _figure('computer starts a turn -> working', starts);
  _figure('computer stops it -> not working', stops);

  await _sendAndRead(phone);
}

/// From a press on the phone to the agent reading it.
Future<void> _sendAndRead(_Phone phone) async {
  final mux = phone.mux!;
  final thread = ChatThreadState();
  final pushes = mux.pushEvents.listen((e) {
    if (e['conversation'] == _idle && '${e['ev']}'.startsWith('chat_')) {
      thread.apply(e);
    }
  });
  addTearDown(pushes.cancel);
  final opened = await mux.call('chat_open', {'conversation': _idle});
  expect(opened['ok'], isTrue, reason: '$opened');
  final accepted = <int>[];
  final read = <int>[];
  for (var i = 0; i < _runs; i++) {
    final id = 'e2e-$i';
    final from = Stopwatch()..start();
    final reply = await mux.call('chat_send', {
      'conversation': _idle,
      'client_id': id,
      'text': 'say done',
    });
    expect(reply['ok'], isTrue, reason: '$reply');
    accepted.add(from.elapsedMilliseconds);
    read.add(await _until('read', from, () => thread.sends[id] == 'read'));
    await _until(
      'turn over',
      from,
      () => phone.row(_idle)!.group != AgentGroup.working,
    );
  }
  _figure('phone sends -> computer accepted', accepted);
  _figure('phone sends -> read by the agent', read);
}

Future<void> _silence() async {
  final phone = _Phone(_device);
  addTearDown(phone.dispose);
  await _until('list', Stopwatch()..start(), () => phone.row(_idle) != null);
  final ms = <int>[];
  for (var i = 0; i < _runs; i++) {
    await _do('freeze');
    await Future<void>.delayed(const Duration(seconds: 5));
    await _do('thaw');
    final from = Stopwatch()..start();
    final chat = await _chat('WAIT');
    ms.add(await _until('after silence', from, () => phone.row(chat) != null));
    await _do('interrupt', {'chat': chat});
  }
  _figure('5 s of silence ends -> a new agent shows', ms);
}

Future<void> _restarts() async {
  final phone = _Phone(_device);
  addTearDown(phone.dispose);
  await _until('list', Stopwatch()..start(), () => phone.row(_idle) != null);
  final ms = <int>[];
  for (var i = 0; i < _runs; i++) {
    await _do('stop');
    await Future<void>.delayed(const Duration(seconds: 1));
    await _do('start');
    final from = Stopwatch()..start();
    final chat = await _chat('WAIT');
    ms.add(await _until('after restart', from, () => phone.row(chat) != null));
    await _do('interrupt', {'chat': chat});
  }
  _figure('hostd is up again -> a new agent shows', ms);
}

Future<void> _background() async {
  // All of them wait out the same minute.
  final phones = [for (var i = 0; i < _runs; i++) _Phone(_device)];
  for (final p in phones) {
    addTearDown(p.dispose);
  }
  for (final p in phones) {
    await _until('list', Stopwatch()..start(), () => p.row(_idle) != null);
    p.link.onBackgrounded();
  }
  await Future<void>.delayed(const Duration(seconds: 61));
  final chat = await _chat('WAIT');
  final ms = <int>[];
  for (final p in phones) {
    expect(p.row(chat), isNull, reason: 'nothing reaches a sleeping phone');
    final from = Stopwatch()..start();
    unawaited(p.link.onForegrounded());
    ms.add(await _until('foreground', from, () => p.row(chat) != null));
  }
  await _do('interrupt', {'chat': chat});
  _figure('60 s in background, foreground -> what changed shows', ms);
}

void main() {
  setUpAll(() async {
    await RustLib.init(externalLibrary: ExternalLibrary.open(_native));
    final pair = PairInfo.parse((await _do('pair'))['url'] as String);
    _device = MacDevice(
      nodeId: pair.nodeId,
      name: pair.name,
      addrs: pair.addrs,
    );
    final mux = Multiplexer(
      await FrbTransport.connect(
        secretKeyHex: _key,
        nodeId: pair.nodeId,
        addrs: pair.addrs,
      ),
    );
    final reply = await mux.call('pair', {'code': pair.code, 'name': 'e2e'});
    expect(reply['ok'], isTrue, reason: '$reply');
    await mux.close();
    _idle = await _chat('say done');
    _working = await _chat('WAIT');
    _asking = await _chat('ASK');
  });

  tearDownAll(() {
    if (const bool.fromEnvironment("ONLY")) return;
    // ignore: avoid_print
    print(_report.join('\n'));
  });

  test(
    'three chats of the desktop, no terminal: the list shows all three',
    _threeChats,
  );

  test('connect to the first list', _connect);

  test(
    'a new agent, a state change, a message read',
    _changes,
    timeout: const Timeout(Duration(minutes: 10)),
  );

  test(
    'back after the computer stopped answering for 5 s',
    _silence,
    timeout: const Timeout(Duration(minutes: 10)),
  );

  test(
    'back after hostd restarts',
    _restarts,
    timeout: const Timeout(Duration(minutes: 20)),
  );

  test(
    'back after 60 s in the background',
    _background,
    timeout: const Timeout(Duration(minutes: 10)),
  );
}
