// The list the app opens on: one row an agent with the last thing said, pinned ones as faces, one box to search
// or start a chat, and everything else in the drawer.
// Goldens: flutter test --update-goldens test/agents_home_test.dart

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/agents/roster/roster_cache.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/features/settings/settings_screen.dart';
import 'package:atlas_mobile/main.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

class _Storage extends MacStorage {
  _Storage() : super(storage: const FlutterSecureStorage());
  @override
  Future<List<MacDevice>> loadDevices() async => const [_mac];
  @override
  Future<String?> loadSecretKey() async => 'ab';
}

/// One time for every row, so their order is the same on every run.
final _fiveAgo = DateTime.now().millisecondsSinceEpoch - 300000;

Map<String, Object?> _chat(
  String id,
  String title,
  String state,
  String last, {
  String? now,
  String? needs,
  Map<String, Object?>? look,
}) => {
  'id': 'chat:$id',
  'conversation': id,
  'kind': 'chat',
  'agent': 'claude',
  'title': title,
  'project': 'shop',
  'state': state,
  'last': last,
  'now': now,
  'needs': needs,
  'look': ?look,
  // Five minutes ago whenever it runs, so the picture stays the same.
  'since_ms': _fiveAgo,
};

Map<String, Script> _computer([List<Map<String, Object?>>? agents]) => {
  'info': (_) => const Answer({
    'proto': kAppProto,
    'caps': ['one_agent'],
    'scopes': ['read', 'act', 'approve'],
  }),
  'project_list': (_) => const Answer({'projects': <Object>[]}),
  'agent_status_all': (_) => const Answer({'panes': <String, Object?>{}}),
  'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
  'crew_servers': (_) => const Answer({'servers': <Object>[]}),
  'agents_overview': (_) => Answer({
    'rev': '1',
    'agents':
        agents ??
        [
          _chat(
            'a',
            'Welcome discount',
            'working',
            'Reading the price list',
            now: 'Running the tests',
          ),
          _chat('b', 'Release notes', 'idle', 'I wrote the notes for 1.4.'),
          _chat('c', 'Payments', 'done', 'The webhook is fixed.'),
        ],
  }),
};

/// Nine chats, one of them waiting for the person.
List<Map<String, Object?>> _many() => [
  _chat('w', 'Deploy da loja', 'blocked', 'Vou publicar', needs: 'approval'),
  for (final (i, (title, last)) in [
    ('Cupom de boas-vindas', 'O cupom agora vence em 30 dias.'),
    ('Notas da versão', 'Escrevi as notas da 1.4.'),
    ('Pagamentos', 'O webhook foi corrigido.'),
    ('Busca do catálogo', 'Índice criado, busca em 12 ms.'),
    ('Página de devoluções', 'Abri o PR, tudo verde.'),
    ('Estoque por loja', 'Falta decidir o nome da coluna.'),
    ('E-mails de pedido', 'Reescrevi os três modelos.'),
    ('Testes do carrinho', '42 testes, todos passando.'),
  ].indexed)
    _chat(
      '$i',
      title,
      i < 2 ? 'working' : 'idle',
      last,
      // Some chats were given a face of their own.
      look: i.isOdd
          ? {'accessory': 'none', 'palette': i % 6, 'shape': i % 3}
          : null,
    ),
];

/// [cached]: rows kept from before, and a computer that does not answer.
Future<void> _launch(
  WidgetTester t, {
  Locale locale = const Locale('en'),
  double scale = 1,
  List<Map<String, Object?>>? agents,
  bool cached = false,
}) async {
  t.view.devicePixelRatio = 1;
  t.view.physicalSize = const Size(390, 780);
  t.view.padding = const FakeViewPadding(top: 47, bottom: 34);
  t.view.viewPadding = const FakeViewPadding(top: 47, bottom: 34);
  addTearDown(t.view.reset);
  final router = buildRouter();
  addTearDown(router.dispose);
  final kept = RosterCache(Future.value());
  if (cached) {
    final since = DateTime.now().millisecondsSinceEpoch - 300000;
    kept.put(
      ComputerAgents(
        _mac,
        readAt: DateTime.now(),
        rows: [
          for (final (i, (title, said)) in [
            ('Pagamentos', 'O webhook foi corrigido.'),
            ('Notas da versão', 'Escrevi as notas da 1.4.'),
          ].indexed)
            AgentRow(
              device: _mac,
              pane: 'chat:$i',
              kind: AgentKind.chat,
              title: title,
              said: said,
              status: AgentStatus(
                state: 'idle',
                agent: 'claude',
                updatedAt: since,
                stateStartedAt: since,
              ),
            ),
        ],
      ),
    );
  }
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        if (cached) rosterCacheProvider.overrideWithValue(kept),
        macStorageProvider.overrideWithValue(_Storage()),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => cached
              ? Completer<Transport>().future
              : ScriptedComputer(_computer(agents)),
        ),
        onboardingSeenProvider.overrideWith((_) => true),
      ],
      child: MaterialApp.router(
        debugShowCheckedModeBanner: false,
        theme: atlasTheme(),
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        routerConfig: router,
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context).copyWith(
            textScaler: TextScaler.linear(scale),
            disableAnimations: true,
          ),
          child: atlasGround(context, child),
        ),
      ),
    ),
  );
  await settle(t);
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

Finder _row(String title) =>
    find.ancestor(of: find.text(title), matching: find.byType(AgentRowTile));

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

void main() {
  setUpAll(_fonts);
  setUp(() => FlutterSecureStorage.setMockInitialValues({}));

  testWidgets('golden: cached first frame', (t) async {
    await _launch(t, locale: const Locale('pt', 'BR'), cached: true);
    expect(find.byType(AgentRowTile), findsNWidgets(2));
    await expectLater(
      find.byType(MaterialApp),
      matchesGoldenFile('goldens/agents_home_cached.png'),
    );
    await _close(t);
  });

  testWidgets(
    'a row is its name and the last thing said, with no state words',
    (t) async {
      await _launch(t);
      expect(find.text('Running the tests'), findsOneWidget);
      expect(find.text('I wrote the notes for 1.4.'), findsOneWidget);
      for (final word in ['Working', 'Idle', 'Done', 'shop', 'claude']) {
        expect(find.textContaining(word), findsNothing, reason: word);
      }
      // Only the working one carries a mark.
      expect(find.byKey(const ValueKey('face-mark')), findsOneWidget);
      await _close(t);
    },
  );

  testWidgets('a long press pins an agent on top, and it stays pinned', (
    t,
  ) async {
    await _launch(t);
    await t.longPress(_row('Release notes'));
    await settle(t);
    expect(find.byType(PinnedFace), findsOneWidget);
    expect(_row('Release notes'), findsNothing);
    await _close(t);
    await _launch(t);
    expect(find.byType(PinnedFace), findsOneWidget);
    await t.longPress(find.byType(PinnedFace));
    await settle(t);
    expect(find.byType(PinnedFace), findsNothing);
    await _close(t);
  });

  testWidgets('the box narrows the list, and @ starts a chat', (t) async {
    await _launch(t);
    await t.enterText(find.byType(TextField), 'webhook');
    await settle(t);
    expect(_row('Payments'), findsOneWidget);
    expect(_row('Release notes'), findsNothing);
    await t.enterText(find.byType(TextField), 'zzz');
    await settle(t);
    expect(find.text('Nothing matches "zzz"'), findsOneWidget);
    await t.enterText(find.byType(TextField), '@');
    await settle(t);
    expect(find.byType(BottomSheet), findsOneWidget);
    await _close(t);
  });

  testWidgets('everything else is in the drawer', (t) async {
    await _launch(t);
    expect(find.byIcon(Icons.settings_outlined), findsNothing);
    for (final (label, screen) in [
      ('Projects', HomeScreen),
      ('Settings', SettingsScreen),
    ]) {
      await t.tap(find.byType(DrawerButton));
      await settle(t);
      await t.tap(find.widgetWithText(ListTile, label));
      await settle(t);
      expect(find.byType(screen), findsOneWidget, reason: label);
      await t.tap(find.byType(BackButton));
      await settle(t);
    }
    await _close(t);
  });

  for (final (name, locale, scale, agents) in [
    ('en', const Locale('en'), 1.0, null),
    ('pt', const Locale('pt', 'BR'), 1.0, null),
    ('pt_large', const Locale('pt', 'BR'), 2.0, null),
    ('pt_many', const Locale('pt', 'BR'), 1.0, _many()),
    ('pt_empty', const Locale('pt', 'BR'), 1.0, <Map<String, Object?>>[]),
  ]) {
    testWidgets('golden: $name', (t) async {
      await FlutterSecureStorage().write(
        key: 'atlas_mobile.pins',
        value: '["mac-1/chat:c"]',
      );
      await _launch(t, locale: locale, scale: scale, agents: agents);
      expect(t.takeException(), isNull);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/agents_home_$name.png'),
      );
      await _close(t);
    });
  }
}
