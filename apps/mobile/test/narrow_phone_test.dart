// A small phone (360x640) in Portuguese with the text at 1.3: words are not cut or broken in two, rows do not
// squeeze their text into a column and the last button of a sheet can be reached.
import 'dart:io';

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/list/crew_deck.dart';
import 'package:atlas_mobile/features/pair/pair_screen.dart';
import 'package:atlas_mobile/features/projects/detail/service_card.dart';
import 'package:atlas_mobile/features/projects/project_metrics.dart';
import 'package:atlas_mobile/features/settings/settings_screen.dart';
import 'package:atlas_mobile/core/protocol/agent_history.dart';
import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/features/agents/chat/chat_app_bar.dart';
import 'package:atlas_mobile/features/agents/tree/now_strip.dart';
import 'package:atlas_mobile/features/projects/detail/kpis.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// The real text font: with the test font (every letter a square) nothing would fit anyway.
Future<void> _roboto() async {
  final flutter = Platform.environment['FLUTTER_ROOT']!;
  final loader = FontLoader('Roboto');
  // Every weight: titles are bold, and wider than regular.
  for (final weight in ['Regular', 'Medium', 'Bold']) {
    final file = File(
      '$flutter/bin/cache/artifacts/material_fonts/Roboto-$weight.ttf',
    );
    loader.addFont(Future.value(file.readAsBytesSync().buffer.asByteData()));
  }
  await loader.load();
}

Future<void> _pump(WidgetTester t, Widget child) async {
  await t.binding.setSurfaceSize(const Size(360, 640));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.view.physicalSize = const Size(360, 640);
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  t.platformDispatcher.textScaleFactorTestValue = 1.3;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage([_mac])),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => demoTransport(),
        ),
        permissionsProvider.overrideWithValue(FakePermissions()),
      ],
      child: MaterialApp(
        theme: atlasTheme(),
        builder: atlasGround,
        locale: const Locale('pt', 'BR'),
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: child,
      ),
    ),
  );
  await settle(t);
}

/// A one-line text narrower than its words is cut.
bool _cut(WidgetTester t, Finder text) {
  final p = t.renderObject<RenderParagraph>(
    find.descendant(of: text, matching: find.byType(RichText)),
  );
  return p.didExceedMaxLines ||
      p.getMaxIntrinsicWidth(double.infinity) > p.size.width + .5;
}

void main() {
  setUpAll(_roboto);

  testWidgets('the pairing screen keeps its title whole', (t) async {
    await _pump(t, const PairScreen());
    final title = find.descendant(
      of: find.byType(AppBar),
      matching: find.byType(Text),
    );
    expect(_cut(t, title.first), isFalse);
  });

  testWidgets('a permission row puts its button under the words', (t) async {
    await _pump(t, const SettingsScreen());
    final button = find.widgetWithText(TextButton, 'Abrir configurações');
    await t.scrollUntilVisible(
      button,
      100,
      scrollable: find.byType(Scrollable).first,
    );
    final l = lookupAppLocalizations(const Locale('pt', 'BR'));
    final words = find.text(l.mobile_settings_screen_direct_wi_fi_if);
    expect(
      t.getRect(button).top,
      greaterThanOrEqualTo(t.getRect(words).bottom),
    );
  });

  testWidgets("a service's sheet reaches its Logs button", (t) async {
    await _pump(
      t,
      Scaffold(
        body: ServiceCard(
          svc: const ServiceRow(
            name: 'web',
            state: 'running',
            port: 7980,
            url: 'https://web.checkout-experiments.atlas.example.dev/admin/dashboard',
            lastLine: 'GET /orders/4105 200 13ms',
            dependsOn: ['migrate'],
          ),
          mem: const [1, 3, 2],
          color: Colors.blue,
          busy: false,
          onOp: (_) {},
          onLogs: () {},
        ),
      ),
    );
    await t.tap(find.text('web'));
    await settle(t);
    final sheet = t.getRect(find.byType(BottomSheet));
    final logs = find.descendant(
      of: find.byType(BottomSheet),
      matching: find.textContaining('Logs'),
    );
    expect(t.getRect(logs).bottom, lessThanOrEqualTo(sheet.bottom));
    expect(t.getRect(logs).bottom, lessThanOrEqualTo(640));
  });

  testWidgets('the crew deck breaks no state word and cuts no pill', (t) async {
    CrewEntry mate(String id, String name, String state) => (
      crewmate: CrewmateEntry.fromJson({
        'id': id,
        'name': name,
        'state': state,
        'agent': 'claude',
        'queued': 0,
      }),
      device: _mac,
      hostName: 'h',
      online: true,
    );
    await _pump(
      t,
      Scaffold(
        body: SingleChildScrollView(
          child: CrewDeck(
            entries: [
              mate('a', 'Bia', 'working'),
              mate('b', 'Duda', 'needs_you'),
            ],
            onOpen: (_) {},
            onRecruit: () {},
          ),
        ),
      ),
    );
    final l = lookupAppLocalizations(const Locale('pt', 'BR'));
    final working = find.text(CrewState.working.wordIn(l));
    expect(_cut(t, working), isFalse, reason: '"Trabalhando" broken in two');
    final pill = find.text(l.mobile_crew_list_crew_deck_need_you(1));
    expect(_cut(t, pill), isFalse);
  });
  for (final side in [0.0, 8.0, 24.0, 40.0]) {
    testWidgets("no number of a project is alone on a line ($side)", (t) async {
      await _pump(
        t,
        Scaffold(
          body: Padding(
            padding: EdgeInsets.all(side),
            child: const ProjectKpis(
              snap: ProjectSnapshot(
                id: 'p',
                name: 'shop',
                root: '/p',
                running: true,
                services: [
                  ServiceRow(name: 'api', state: 'running', memMb: 820),
                ],
              ),
            ),
          ),
        ),
      );
      final l = lookupAppLocalizations(const Locale('pt', 'BR'));
      final labels = [
        l.mobile_agents_tree_status_running,
        l.mobile_projects_kpis_errors,
        l.mobile_projects_kpis_restarts,
        l.mobile_projects_kpis_memory,
        'CPU',
      ];
      final rows = <double, int>{};
      for (final label in labels) {
        rows.update(
          t.getRect(find.text(label)).top,
          (n) => n + 1,
          ifAbsent: () => 1,
        );
      }
      expect(rows.values, everyElement(greaterThan(1)));
    });
  }

  testWidgets('the agent chat keeps its title, state and numbers whole', (
    t,
  ) async {
    const status = AgentStatus(
      state: 'blocked',
      agent: 'claude',
      model: 'claude-sonnet',
      updatedAt: 0,
      stateStartedAt: 0,
    );
    await _pump(
      t,
      Builder(
        builder: (context) => Scaffold(
          appBar: agentChatAppBar(
            context,
            status: status,
            history: const AgentHistory(title: 'Index orders.created_at'),
            sub: null,
            onSwitch: () {},
            onHub: () {},
            onTerminal: () {},
          ),
          body: const NowStrip(
            node: AgentNode(
              id: '',
              status: 'completed',
              durationMs: 3000,
              tokens: 48200,
              cost: .31,
              toolCount: 2,
            ),
            since: 0,
          ),
        ),
      ),
    );
    for (final text in [
      find.text('Index orders.created_at'),
      find.textContaining('Precisa de'),
      find.textContaining('48.2k'),
    ]) {
      expect(_cut(t, text), isFalse, reason: '$text');
    }
  });
}
