// Goldens of the Agents tab and of a subagent's screen. Record with:
// atlas run --heavy -- flutter test --no-pub --update-goldens test/agents_golden_test.dart
import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/agents/session_feed.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'MacBook of Ana');

/// Real glyphs: with the test font every letter is a square.
Future<void> _fonts() async {
  final root = Platform.environment['FLUTTER_ROOT']!;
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
  // Also for the families a test machine does not have: the monospace and styles that name none.
  for (final family in ['Roboto', 'Menlo', 'FlutterTest']) {
    await load(family, [
      'Roboto-Regular.ttf',
      'Roboto-Medium.ttf',
      'Roboto-Bold.ttf',
    ]);
  }
}

/// [ago] before now, so "4m" reads the same on every run.
int _since(Duration ago) =>
    DateTime.now().millisecondsSinceEpoch - ago.inMilliseconds;

Map<String, Object?> _agent(
  String pane,
  String state,
  String title,
  String project, {
  Duration ago = const Duration(minutes: 4, seconds: 30),
  String? now,
  Map<String, int> subs = const {},
}) => {
  'pane': pane,
  'agent': 'omp',
  'title': title,
  'project': project,
  'worktree': null,
  'state': state,
  'since_ms': _since(ago),
  'now': now,
  'subs': {'running': 0, 'waiting': 0, 'done': 0, 'failed': 0, ...subs},
};

Map<String, Object?> _chatRow(
  String id,
  String title,
  String state,
  String agent, {
  String? parent,
  String? needs,
}) => {
  'id': 'chat:$id',
  'kind': 'chat',
  'conversation': id,
  'agent': agent,
  'name': 'market/$agent',
  'title': title,
  'project': 'market',
  'state': state,
  'needs': needs,
  'parent': ?parent,
  'since_ms': _since(const Duration(minutes: 5, seconds: 30)),
  'subs': {'running': 0, 'waiting': 0, 'done': 0, 'failed': 0},
};

Map<String, Script> _computer(
  List<Map<String, Object?>> agents, {
  List<Map<String, Object?>> approvals = const [],
}) => {
  'agent_status_all': (_) => Answer({
    'panes': {
      for (final a in agents)
        a['pane'] as String: {
          'state': a['state'],
          'agent': a['agent'],
          'updated_at': a['since_ms'],
          'state_started_at': a['since_ms'],
          if (a['state'] == 'done')
            'last_message': 'Pull request opened, all checks green.',
        },
    },
    'pending_approvals': approvals,
  }),
  'project_list': (_) => const Answer({'projects': <Object>[]}),
  'agents_overview': (_) => Answer({
    'rev': 'r1',
    'agents': [
      ...agents,
      if (agents.length > 1) ...[
        _chatRow('lead', 'Welcome discount', 'working', 'claude'),
        _chatRow(
          'reader',
          'Check the price list',
          'blocked',
          'codex',
          parent: 'chat:lead',
          needs: 'approval',
        ),
      ],
    ],
  }),
  'info': (_) => const Answer({
    'proto': kAppProto,
    'caps': ['mobile', 'one_agent', 'agent_sessions', 'crew'],
    'version': '1.0.0',
  }),
  // A crewmate in the same list, its times in whole minutes so the recording does not depend on the clock.
  'crewmate_list': (_) => Answer({
    'crewmates': agents.isEmpty
        ? <Object>[]
        : [
            {
              'id': 'reviewer',
              'name': 'Reviewer',
              'role': 'Reviews pull requests',
              'agent': 'claude',
              'state': 'idle',
              'last': {
                'text': 'Reviewed the checkout change',
                'state': 'done',
                'ts': _since(const Duration(minutes: 40, seconds: 30)) ~/ 1000,
              },
            },
          ],
  }),
};

List<Map<String, Object?>> _many() => [
  _agent(
    'p1',
    'working',
    'Fix the coupon that never expires',
    'market',
    now: 'Checking prices against the catalogue',
    subs: {'running': 3, 'done': 1},
  ),
  _agent(
    'p2',
    'blocked',
    'Publish the new price page',
    'shop',
    ago: const Duration(minutes: 2, seconds: 30),
  ),
  _agent(
    'p3',
    'waiting',
    'Choose when a basket is emptied',
    'bakery',
    ago: const Duration(minutes: 9, seconds: 30),
  ),
  _agent(
    'p4',
    'working',
    'Show the stock on each product card',
    'market',
    now: 'Reading cart.rs',
    ago: const Duration(minutes: 16, seconds: 30),
    subs: {'running': 1, 'failed': 1},
  ),
  _agent(
    'p5',
    'done',
    'Escrever a página de devoluções e trocas da loja para quem compra pela primeira vez',
    'docs',
    ago: const Duration(hours: 2, minutes: 5),
  ),
];

List<Map<String, Object?>> _approval() => [
  {
    'ev': 'agent_approval',
    'pane_key': 'p2',
    'req': 'r-1',
    'tool_name': 'bash',
    'tool_input': {'command': 'bun run deploy shop'},
    'agent': 'omp',
  },
];

Future<void> _wait(WidgetTester t, [int tenths = 15]) async {
  for (var i = 0; i < tenths; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

/// The app's theme, its filled button naming the test's font: the theme gives that label a weight and
/// no family (the phone's own font on a device), which a test draws as black bars.
ThemeData _theme() {
  final theme = atlasTheme();
  final style = theme.filledButtonTheme.style!;
  return theme.copyWith(
    filledButtonTheme: FilledButtonThemeData(
      style: style.copyWith(
        textStyle: WidgetStatePropertyAll(
          theme.textTheme.labelLarge!.copyWith(
            fontFamily: 'Roboto',
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    ),
  );
}

/// The screen under test as the app shows it: [pushed] on a parent route when it has one.
class _Parent extends StatefulWidget {
  const _Parent(this.child);
  final Widget child;

  @override
  State<_Parent> createState() => _ParentState();
}

class _ParentState extends State<_Parent> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => widget.child));
    });
  }

  @override
  Widget build(BuildContext context) => const Scaffold(body: SizedBox.shrink());
}

Future<void> _pump(
  WidgetTester t,
  Widget home, {
  bool pushed = false,
  required Future<ScriptedComputer> Function() dial,
  Locale locale = const Locale('en'),
  double scale = 1,
}) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.view.physicalSize = const Size(393, 852);
  t.view.devicePixelRatio = 1;
  addTearDown(t.view.reset);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
        transportFactoryProvider.overrideWithValue((_, _) => dial()),
      ],
      child: MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: _theme(),
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context).copyWith(
            textScaler: TextScaler.linear(scale),
            disableAnimations: true,
          ),
          child: atlasGround(context, child),
        ),
        home: pushed ? _Parent(home) : home,
      ),
    ),
  );
  await _wait(t);
}

Future<void> _golden(WidgetTester t, String name) async {
  await expectLater(
    find.byType(MaterialApp),
    matchesGoldenFile('goldens/agents_$name.png'),
  );
  await t.pumpWidget(const SizedBox());
  await _wait(t, 310);
}

const _caps = ['mobile', agentSessionsCap];

Future<ScriptedComputer> Function() _serve(Map<String, Script> scripts) =>
    () async => ScriptedComputer({...scripts}, caps: _caps);

/// The subagent screen over a computer whose transcript reads [history].
Future<void> _sub(
  WidgetTester t,
  Script history, {
  String status = 'running',
  Locale locale = const Locale('en'),
  double scale = 1,
}) {
  final state = status == 'running' ? 'working' : 'done';
  return _pump(
    t,
    ChatScreen.terminal(
      device: _mac,
      paneKey: 'p1',
      initial: AgentStatus(
        state: state,
        agent: 'omp',
        prompt: 'PARENT PROMPT',
        updatedAt: 1,
        stateStartedAt: 1,
      ),
      title: 'agent',
      sub: 'CartReader',
    ),
    pushed: true,
    dial: _serve({
      'agent_status_all': (_) => Answer({
        'panes': {
          'p1': {'state': state, 'agent': 'omp'},
        },
        'pending_approvals': <Object>[],
      }),
      'agent_tree': (_) => Answer({
        'nodes': [
          {
            'id': '',
            'status': 'running',
            'name': 'CUPOM: o desconto de boas-vindas nunca expira no carrinho',
          },
          {
            'id': 'CartReader',
            'parent': '',
            'name': 'CartReader',
            'status': status,
            'now': status == 'running' ? 'Waiting for the price list' : null,
            'updated_at': _since(const Duration(minutes: 3, seconds: 30)),
            'duration_ms': 1004000,
          },
        ],
      }),
      'agent_history': history,
    }),
    locale: locale,
    scale: scale,
  );
}

Answer _transcript(Map<String, dynamic> _) => const Answer({
  'items': [
    {
      'kind': 'user',
      'text':
          '# Target\nThe person who buys: Ana, a new customer of a small bakery, usually on a phone and '
          'often in a hurry. She wants to know why the discount is still offered.',
    },
    {
      'kind': 'assistant',
      'text': 'The coupon is checked only when it is created. Moving the check to the basket.',
    },
    {
      'kind': 'tool',
      'id': 't',
      'name': 'bash',
      'intent': 'Checking prices against the catalogue',
      'detail': 'bun run check',
      'status': 'ok',
    },
  ],
  'truncated': false,
});

void main() {
  setUpAll(_fonts);

  for (final (name, locale, scale) in [
    ('', const Locale('en'), 1.0),
    ('_pt', const Locale('pt', 'BR'), 1.0),
    ('_large', const Locale('pt', 'BR'), 2.0),
  ]) {
    testWidgets('the Agents tab with many$name', (t) async {
      await _pump(
        t,
        const AgentsScreen(),
        dial: _serve(_computer(_many(), approvals: _approval())),
        locale: locale,
        scale: scale,
      );
      expect(t.takeException(), isNull);
      await _golden(t, 'many$name');
    });

    testWidgets('a running subagent$name', (t) async {
      await _sub(t, _transcript, locale: locale, scale: scale);
      expect(find.textContaining('PARENT'), findsNothing);
      expect(t.takeException(), isNull);
      await _golden(t, 'sub_running$name');
    });
  }

  testWidgets('the Agents tab with one', (t) async {
    await _pump(
      t,
      const AgentsScreen(),
      dial: _serve(_computer(_many().take(1).toList())),
    );
    await _golden(t, 'one');
  });

  testWidgets('the Agents tab with none', (t) async {
    await _pump(t, const AgentsScreen(), dial: _serve(_computer(const [])));
    await _golden(t, 'none');
  });

  testWidgets('the Agents tab with one that needs you', (t) async {
    await _pump(
      t,
      const AgentsScreen(),
      dial: _serve(_computer([_many()[1]], approvals: _approval())),
    );
    // The row says what is asked; it is answered in the chat, which the row opens.
    expect(find.textContaining('bun run deploy shop'), findsOneWidget);
    expect(find.text('Allow'), findsNothing);
    await _golden(t, 'needs_you');
  });

  testWidgets('a computer that went away keeps its rows, dated', (t) async {
    ScriptedComputer? link;
    await _pump(
      t,
      const AgentsScreen(),
      dial: () async {
        if (link != null) throw StateError('unreachable');
        return link = ScriptedComputer(_computer(_many()), caps: _caps);
      },
    );
    await link!.close();
    await _wait(t, 25);
    expect(find.textContaining('is away'), findsOneWidget);
    expect(find.text('Fix the coupon that never expires'), findsOneWidget);
    await _golden(t, 'away');
  });

  testWidgets('a screen reader hears an agent row as one sentence', (t) async {
    final handle = t.ensureSemantics();
    await _pump(
      t,
      const AgentsScreen(),
      dial: _serve(_computer(_many().take(1).toList())),
    );
    expect(
      find.bySemanticsLabel(
        'omp, Fix the coupon that never expires, market, MacBook of Ana, '
        'Checking prices against the catalogue, 4m',
      ),
      findsOneWidget,
    );
    handle.dispose();
    await t.pumpWidget(const SizedBox());
    await _wait(t, 310);
  });

  testWidgets('a subagent loading', (t) async {
    await _sub(t, (_) => Completer<Answer>().future);
    await _golden(t, 'sub_loading');
  });

  testWidgets('a subagent that could not be read', (t) async {
    await _sub(
      t,
      (_) =>
          const Answer.refused('unreadable', code: 'agent.session_unreadable'),
      status: 'completed',
    );
    await _golden(t, 'sub_unreadable');
  });

  testWidgets('a subagent that failed', (t) async {
    await _sub(t, _transcript, status: 'failed');
    await _golden(t, 'sub_failed');
  });

  testWidgets('a subagent that is done', (t) async {
    await _sub(t, _transcript, status: 'completed');
    await _golden(t, 'sub_done');
  });
}
