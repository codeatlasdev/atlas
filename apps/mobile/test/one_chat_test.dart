// The one chat: back, who it is in the middle and "..."; an empty chat asks one question with the keyboard up;
// what is sent is on screen on the very next frame; the date once; the way back to the end.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/timeline/chat_messages.dart';
import 'package:atlas_mobile/features/chat/attach.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

Map<String, Object?> _line(int seq, String turn, Map<String, Object?> more) => {
  'conversation': 'k',
  'gen': 1,
  'seq': seq,
  'turn': turn,
  'ts': DateTime.now().millisecondsSinceEpoch ~/ 1000 - 90 + seq,
  ...more,
};

/// [turns] finished exchanges of today.
List<Map<String, Object?>> _said(int turns) => [
  for (var i = 0; i < turns; i++) ...[
    _line(i * 2 + 1, 't$i', {
      'prompt': {'client_id': 'c$i', 'text': 'question $i'},
      'event': {'type': 'turn_started'},
    }),
    _line(i * 2 + 2, 't$i', {
      'event': {'type': 'turn_completed', 'result': 'done'},
    }),
  ],
];

ScriptedComputer _computer({
  int turns = 0,
  Completer<Answer>? sending,
  List<Map<String, Object?>> asks = const [],
}) => ScriptedComputer({
  'info': (_) => const Answer({
    'proto': kAppProto,
    'caps': ['one_agent', 'crew'],
    'scopes': ['read', 'act', 'approve'],
  }),
  'chat_open': (_) => Answer({
    'conversation': 'k',
    'agent': 'claude',
    'title': 'Welcome discount',
    'cwd': '/w/shop',
    'asks': asks,
  }),
  'chat_since': (_) {
    final lines = _said(turns);
    return Answer({'gen': 1, 'seq': lines.length, 'events': lines});
  },
  'chat_send': (_) => sending?.future ?? const Answer(<String, Object?>{}),
  'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
  'crew_servers': (_) => const Answer({'servers': <Object>[]}),
});

class _Files extends AttachPort {
  const _Files();
  @override
  Future<List<PickedFile>> files() async => [
    PickedFile('error.log', bytes: Uint8List(900), size: 900),
    PickedFile(
      'screen.png',
      bytes: base64.decode(
        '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',
      ),
      size: 70,
    ),
  ];
}

Future<void> _fonts() async {
  final root =
      [
        Platform.environment['FLUTTER_ROOT'],
        '/opt/homebrew/share/flutter',
        '/usr/local/share/flutter',
        '${Platform.environment['HOME']}/.flutter',
      ].nonNulls.firstWhere(
        (c) => Directory('$c/bin/cache/artifacts/material_fonts').existsSync(),
        orElse: () => '',
      );
  if (root.isEmpty) return;
  Future<void> load(String family, List<String> files) async {
    final loader = FontLoader(family);
    for (final file in files) {
      final bytes = File('$root/bin/cache/artifacts/material_fonts/$file')
          .readAsBytesSync();
      loader.addFont(Future.value(bytes.buffer.asByteData()));
    }
    await loader.load();
  }

  await load('MaterialIcons', ['MaterialIcons-Regular.otf']);
  // Also for the styles that name no family.
  for (final family in [
    'Roboto',
    'Menlo',
    'FlutterTest',
    'Ahem',
    'monospace',
  ]) {
    await load(family, [
      'Roboto-Regular.ttf',
      'Roboto-Medium.ttf',
      'Roboto-Bold.ttf',
    ]);
  }
}

Future<void> _golden(WidgetTester t, String name) async {
  expect(t.takeException(), isNull);
  await expectLater(
    find.byType(MaterialApp),
    matchesGoldenFile('goldens/one_chat_$name.png'),
  );
}

Future<void> _open(
  WidgetTester t,
  ScriptedComputer pc, {
  Locale locale = const Locale('en'),
}) async {
  await t.binding.setSurfaceSize(const Size(390, 780));
  addTearDown(() => t.binding.setSurfaceSize(null));
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
        transportFactoryProvider.overrideWithValue((_, _) async => pc),
        attachPortProvider.overrideWithValue(const _Files()),
      ],
      child: MaterialApp(
        debugShowCheckedModeBanner: false,
        // The theme's button words name no family: a test would draw them as squares.
        theme: atlasTheme().copyWith(
          filledButtonTheme: FilledButtonThemeData(
            style: atlasTheme().filledButtonTheme.style!.copyWith(
              textStyle: const WidgetStatePropertyAll(
                TextStyle(fontFamily: 'Roboto', fontWeight: FontWeight.w600),
              ),
            ),
          ),
        ),
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: ChatScreen.chat(device: _mac, conversation: 'k'),
      ),
    ),
  );
  await settle(t);
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

void main() {
  setUpAll(_fonts);
  setUp(() => FlutterSecureStorage.setMockInitialValues({}));

  const pt = Locale('pt', 'BR');

  testWidgets('golden: empty', (t) async {
    await _open(t, _computer(), locale: pt);
    await _golden(t, 'empty');
    await _close(t);
  });

  testWidgets('golden: approval', (t) async {
    await _open(
      t,
      _computer(
        turns: 1,
        asks: [
          {
            'id': 'r',
            'kind': 'approval',
            'tool': 'Bash',
            'input': {'command': 'bun run deploy shop'},
          },
        ],
      ),
      locale: pt,
    );
    await _golden(t, 'approval');
    await _close(t);
  });

  testWidgets('golden: a picture and a file ready to go', (t) async {
    await _open(t, _computer(turns: 2), locale: pt);
    await t.tap(find.bySemanticsLabel('Adicionar'));
    await settle(t);
    await t.tap(find.text('Escolher arquivo'));
    await settle(t);
    await t.enterText(find.byType(TextField), 'veja o erro');
    await settle(t);
    // The picture is decoded by the engine, outside the test's clock.
    await t.runAsync(() => Future<void>.delayed(const Duration(seconds: 1)));
    await t.pump();
    await _golden(t, 'attached');
    await _close(t);
  });

  testWidgets('an empty chat asks one question, with the keyboard up', (
    t,
  ) async {
    await _open(t, _computer());
    expect(find.byType(ChatEmpty), findsOneWidget);
    expect(find.text('What do you want to do?'), findsOneWidget);
    expect(t.testTextInput.isVisible, isTrue);
    await _close(t);
  });

  testWidgets('what is sent is on screen on the next frame', (t) async {
    final answer = Completer<Answer>();
    await _open(t, _computer(sending: answer));
    await t.enterText(find.byType(TextField), 'ship it');
    await t.pump();
    await t.tap(find.byIcon(Icons.arrow_upward_rounded));
    await t.pump();
    expect(find.widgetWithText(UserBubble, 'ship it'), findsOneWidget);
    answer.complete(const Answer(<String, Object?>{}));
    await settle(t);
    await _close(t);
  });

  testWidgets('the date is written once for a day', (t) async {
    await _open(t, _computer(turns: 3));
    expect(find.textContaining('Today'), findsOneWidget);
    // Nothing was typed, so no keyboard comes up over what is there to read.
    expect(t.testTextInput.isVisible, isFalse);
    await _close(t);
  });

  testWidgets('away from the end there is a way back to it', (t) async {
    await _open(t, _computer(turns: 30));
    expect(find.byTooltip('Go to the end'), findsNothing);
    await t.drag(find.byType(ListView).first, const Offset(0, 900));
    await settle(t);
    expect(find.text('question 29'), findsNothing);
    await t.tap(find.byTooltip('Go to the end'));
    await settle(t);
    expect(find.text('question 29'), findsOneWidget);
    expect(find.byTooltip('Go to the end'), findsNothing);
    await _close(t);
  });
}
