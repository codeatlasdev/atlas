import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/voice/platform_speech.dart';
import 'package:atlas_mobile/core/voice/read_aloud.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_chat_screen.dart';
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';

import 'support/demo_harness.dart';
import 'support/fake_speech.dart';

// #1245: the crew tab and a crewmate's chat of a server that is being updated say so, and a message sent
// then is held, saying what it waits for.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// The demo computer, mid-update: its `info` says so. Keeps the commands it was sent.
class _Updating implements Transport {
  _Updating(this._inner) {
    _inner.incomingLines.listen((line) {
      final m = jsonDecode(line) as Map<String, dynamic>;
      if (_info.remove(m['id'])) {
        (m['data'] as Map)['upgrading'] = {'wait_s': 120};
      }
      _out.add(jsonEncode(m));
    }, onDone: _out.close);
  }

  final Transport _inner;
  final _out = StreamController<String>.broadcast();
  final _info = <Object?>{};
  final sent = <String>[];

  @override
  Stream<String> get incomingLines => _out.stream;
  @override
  Future<void> close() => _inner.close();
  @override
  Future<void> sendLine(String line) {
    final m = jsonDecode(line) as Map<String, dynamic>;
    sent.add(m['cmd'] as String);
    if (m['cmd'] == 'info') _info.add(m['id']);
    return _inner.sendLine(line);
  }
}

Future<_Updating> _pump(WidgetTester t, Widget home) async {
  final computer = _Updating(demoTransport());
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
        transportFactoryProvider.overrideWithValue((_, _) async => computer),
        readAloudStoreProvider.overrideWithValue(MemoryReadAloudStore()),
        speechSynthesizerProvider.overrideWithValue(FakeSpeech()),
      ],
      child: MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: home,
      ),
    ),
  );
  await settle(t);
  return computer;
}

/// Unmounts, and lets the window's timer end with it.
Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox.shrink());
  await t.pump(const Duration(seconds: 121));
}

void main() {
  testWidgets('the crew tab says the computer is being updated', (t) async {
    await _pump(t, const CrewScreen());
    expect(find.text('Updating Mac'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a message sent in a chat is held and says what it waits for', (
    t,
  ) async {
    final computer = await _pump(
      t,
      const CrewmateChatScreen(device: _mac, crewmateId: 'crewmate-1'),
    );
    expect(find.text('Updating Mac'), findsOneWidget);
    await t.enterText(find.byType(TextField).last, 'check the header');
    await settle(t);
    await t.tap(find.bySemanticsLabel('Send'));
    await settle(t);
    expect(find.text('Waits for Mac to finish updating'), findsWidgets);
    expect(computer.sent, isNot(contains('crewmate_task')));
    await _close(t);
  });
}
