// Regressions of a strict test of the phone (2027-01-01): ended agents listed as idle, a computer with hostd
// stopped shown as alive, a way out that pointed at a card that was not there, no visible way to start a chat,
// old chats out of reach, blurry pictures, crewmates unlike agents, an old Atlas with no word of why, approvals
// with no warning and a written "yes" that did not allow.

import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/ui/backdrop.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/chat/attach.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/inbox/inbox_providers.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';
import 'support/fonts.dart';
import 'support/scripted_computer.dart';

import 'package:atlas_mobile/core/wall_clock.dart';

import 'support/wall_clock.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

Map<String, Script> _computer({
  List<String> caps = const ['one_agent', 'agent_sessions', 'crew'],
  Map<String, Object?> info = const {},
  Map<String, Script> more = const {},
}) => {
  'info': (_) => Answer({
    'proto': kAppProto,
    'caps': ['mobile', 'push_wants', ...caps],
    'scopes': ['read', 'act', 'approve'],
    'version': '1.4.0',
    ...info,
  }),
  'push_wants': (_) => const Answer(<String, Object?>{}),
  'crew_servers': (_) => const Answer({'servers': <Object>[]}),
  'project_list': (_) => const Answer({'projects': <Object>[]}),
  'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
  'agents_overview': (_) => const Answer({'rev': '1', 'agents': <Object>[]}),
  'agent_status_all': (_) => const Answer({'panes': <String, Object?>{}}),
  ...more,
};

Map<String, Script> _pane({
  String state = 'done',
  bool ended = false,
  String? session,
}) => {
  'agent_status_all': (_) => Answer({
    'panes': {
      'p1': {
        'state': state,
        'agent': 'claude',
        'title': 'Fix the coupon',
        'updated_at': 1,
        'state_started_at': 1,
        'ended': ended,
        'session_id': ?session,
      },
    },
    'pending_approvals': <Object>[],
  }),
  'agent_history': (_) => const Answer({
    'items': [
      {'kind': 'user', 'text': 'look at the footer'},
    ],
  }),
  'agent_tree': (_) => const Answer({'nodes': <Object>[]}),
};

ChatScreen _terminal({String state = 'done', bool ended = false, String? s}) =>
    ChatScreen.terminal(
      device: _mac,
      paneKey: 'p1',
      initial: AgentStatus(
        state: state,
        agent: 'claude',
        sessionId: s,
        ended: ended,
        updatedAt: 1,
        stateStartedAt: 1,
      ),
      title: 'Fix the coupon',
    );

/// A chat `k` of the computer with [asks] waiting.
Map<String, Script> _chat({
  List<Map<String, Object?>> asks = const [],
  bool working = false,
  List<String> pictures = const [],
}) => {
  'chat_open': (a) => Answer({
    'conversation': 'k',
    'agent': 'claude',
    'title': 'Welcome discount',
    'cwd': '/w/shop',
    'running': working,
    'capabilities': {'images': true},
    'asks': asks,
  }),
  'chat_since': (_) {
    final now = wallClock().millisecondsSinceEpoch ~/ 1000;
    final lines = [
      if (working || pictures.isNotEmpty)
        {
          'gen': 1,
          'seq': 1,
          'turn': 't',
          'ts': now,
          'prompt': {'client_id': 'c', 'text': 'look'},
          if (pictures.isNotEmpty)
            'pictures': [
              for (final p in pictures) {'hash': p},
            ],
          'event': {'type': 'turn_started'},
        },
    ];
    return Answer({'gen': 1, 'seq': lines.length, 'events': lines});
  },
  'chat_send': (_) => const Answer(<String, Object?>{}),
  'chat_answer': (_) => const Answer(<String, Object?>{}),
};

Map<String, Object?> _approval(String command) => {
  'id': 'r',
  'kind': 'approval',
  'tool': 'Bash',
  'input': {'command': command},
};

Future<void> _settle(WidgetTester t, [int frames = 12]) async {
  for (var i = 0; i < frames; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

Future<ScriptedComputer> _pump(
  WidgetTester t,
  Widget screen,
  Map<String, Script> scripts, {
  List<Override> overrides = const [],
  Locale locale = const Locale('en'),
}) async {
  final pc = ScriptedComputer(scripts);
  await t.binding.setSurfaceSize(const Size(390, 800));
  addTearDown(() => t.binding.setSurfaceSize(null));
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage([_mac])),
        transportFactoryProvider.overrideWithValue((_, _) async => pc),
        permissionsProvider.overrideWithValue(FakePermissions()),
        ...overrides,
      ],
      child: MaterialApp(
        theme: goldenTheme(),
        builder: atlasGround,
        debugShowCheckedModeBanner: false,
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: screen,
      ),
    ),
  );
  await _settle(t);
  return pc;
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

/// hostd stops: after two silent seconds the phone says so.
Future<void> _goQuiet(WidgetTester t, ScriptedComputer pc) async {
  pc.silent = true;
  await _settle(t, 35);
}

Future<void> _say(WidgetTester t, String words) async {
  await t.enterText(find.byType(TextField), words);
  await t.pump(const Duration(seconds: 1));
  await t.tap(find.byTooltip('Send message'));
  await _settle(t);
}

class _Files extends AttachPort {
  const _Files();
  @override
  Future<List<PickedFile>> files() async => [
    PickedFile(
      'notes.txt',
      bytes: Uint8List.fromList(utf8.encode('notes')),
      size: 5,
    ),
  ];
}

void main() {
  fixWallClock();
  setUpAll(loadFonts);

  for (final (tag, locale) in [
    ('en', const Locale('en')),
    ('pt', const Locale('pt')),
  ]) {
    Future<void> shot(
      WidgetTester t,
      String name,
      Widget screen,
      Map<String, Script> scripts, {
      bool quiet = false,
    }) async {
      final pc = await _pump(t, screen, scripts, locale: locale);
      if (quiet) await _goQuiet(t, pc);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_${name}_$tag.png'),
      );
      await _close(t);
    }

    testWidgets('golden $tag: a chat whose computer is away', (t) async {
      await shot(
        t,
        'away',
        ChatScreen.chat(device: _mac, conversation: 'k'),
        _computer(more: _chat(working: true)),
        quiet: true,
      );
    });

    testWidgets('golden $tag: an ended agent', (t) async {
      await shot(
        t,
        'ended',
        _terminal(ended: true, s: 'sess-1'),
        _computer(more: _pane(ended: true, session: 'sess-1')),
      );
    });

    testWidgets('golden $tag: a risky approval', (t) async {
      await shot(
        t,
        'risk',
        ChatScreen.chat(device: _mac, conversation: 'k'),
        _computer(
          more: _chat(
            asks: [
              _approval(
                'bun run build && git push --force origin main && rm -rf dist',
              ),
            ],
          ),
        ),
      );
    });

    testWidgets('golden $tag: a terminal agent that asks', (t) async {
      await shot(
        t,
        'terminal_asks',
        _terminal(state: 'waiting'),
        _computer(more: _pane(state: 'waiting')),
      );
    });
  }

  testWidgets('an ended agent is listed as ended, never as idle', (t) async {
    await _pump(t, const AgentsScreen(), _computer(more: _pane(ended: true)));
    expect(find.textContaining('Ended'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a chat on an ended agent says so and goes on in a chat', (
    t,
  ) async {
    final pc = await _pump(
      t,
      _terminal(ended: true, s: 'sess-1'),
      _computer(
        more: {
          ..._pane(ended: true, session: 'sess-1'),
          'chat_open': (a) => const Answer({'conversation': 'k'}),
          'chat_since': (_) =>
              const Answer({'gen': 1, 'seq': 0, 'events': <Object>[]}),
        },
      ),
    );
    expect(find.text('This agent has ended'), findsOneWidget);
    expect(find.byType(TextField), findsNothing);
    await t.tap(find.text('Continue in a chat'));
    await _settle(t);
    final open = pc.sent('chat_open').first;
    expect((open['agent'], open['session_id']), ('claude', 'sess-1'));
    await _close(t);
  });

  testWidgets(
    'a computer that stopped answering: the chat says it, the work is '
    'not "now" and a message is kept',
    (t) async {
      final pc = await _pump(
        t,
        ChatScreen.chat(device: _mac, conversation: 'k'),
        _computer(more: _chat(working: true)),
      );
      await _goQuiet(t, pc);
      expect(find.textContaining('Mac is not answering'), findsOneWidget);
      expect(find.text('Working when last seen'), findsWidgets);
      await _say(t, 'one more thing');
      expect(find.textContaining('Waiting for Mac'), findsOneWidget);
      await _close(t);
    },
  );

  testWidgets('a computer that stopped answering: the list says it', (t) async {
    final pc = await _pump(
      t,
      const AgentsScreen(),
      _computer(more: _pane(state: 'working')),
    );
    await _goQuiet(t, pc);
    expect(find.textContaining('Mac is away'), findsOneWidget);
    expect(find.textContaining('Working when last seen'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a blocked agent with no card here points at its terminal', (
    t,
  ) async {
    await _pump(
      t,
      _terminal(state: 'blocked'),
      _computer(more: _pane(state: 'blocked')),
    );
    expect(find.textContaining('above'), findsNothing);
    expect(find.text('Open the terminal'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a terminal agent that asks a question has the way out as a '
      'button', (t) async {
    await _pump(
      t,
      _terminal(state: 'waiting'),
      _computer(more: _pane(state: 'waiting')),
    );
    expect(find.text('Open the terminal'), findsOneWidget);
    await _close(t);
  });

  testWidgets('with rows on the list, New chat is there and offers crewmates', (
    t,
  ) async {
    await _pump(
      t,
      const AgentsScreen(),
      _computer(
        more: {
          ..._pane(),
          'crewmate_list': (_) => const Answer({
            'crewmates': [
              {
                'id': 'c1',
                'name': 'Reviewer',
                'agent': 'claude',
                'state': 'idle',
              },
            ],
          }),
        },
      ),
    );
    await t.tap(find.text('New chat'));
    await _settle(t);
    expect(find.widgetWithText(ActionChip, 'Reviewer'), findsOneWidget);
    await _close(t);
  });

  testWidgets('the search reaches old chats of the computer', (t) async {
    final pc = await _pump(
      t,
      const AgentsScreen(),
      _computer(
        more: {
          ..._pane(),
          'chat_sessions': (_) => const Answer({
            'sessions': [
              {
                'agent': 'codex',
                'session_id': 's9',
                'title': 'Refund emails',
                'cwd': '/w/shop',
                'updated_ms': 1,
              },
            ],
          }),
          'chat_open': (_) => const Answer({'conversation': 'k9'}),
          'chat_since': (_) =>
              const Answer({'gen': 1, 'seq': 0, 'events': <Object>[]}),
        },
      ),
    );
    await t.enterText(find.byType(TextField), 'refund');
    await _settle(t);
    expect(pc.sent('chat_sessions').last['query'], 'refund');
    await t.tap(find.text('Refund emails'));
    await _settle(t);
    final open = pc.sent('chat_open').first;
    expect((open['agent'], open['session_id']), ('codex', 's9'));
    await _close(t);
  });

  testWidgets('an Atlas that cannot search old chats says so', (t) async {
    await _pump(
      t,
      const AgentsScreen(),
      _computer(
        more: {
          ..._pane(),
          'chat_sessions': (_) =>
              const Answer.refused('unknown variant `chat_sessions`'),
        },
      ),
    );
    await t.enterText(find.byType(TextField), 'refund');
    await _settle(t);
    expect(find.textContaining('cannot search old chats'), findsOneWidget);
    await _close(t);
  });

  testWidgets('an old Atlas is named with its version and what is missing', (
    t,
  ) async {
    await _pump(t, const AgentsScreen(), _computer(caps: [], more: _pane()));
    expect(find.textContaining('Mac runs Atlas 1.4.0'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a tapped picture is read whole, not its thumbnail', (t) async {
    final png = base64.encode(
      base64.decode(
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
      ),
    );
    final pc = await _pump(
      t,
      ChatScreen.chat(device: _mac, conversation: 'k'),
      _computer(
        more: {
          ..._chat(pictures: ['h1']),
          'chat_picture': (_) => Answer({'state': 'ready', 'data': png}),
        },
      ),
    );
    await _settle(t);
    await t.tap(find.byType(Image));
    await _settle(t);
    expect(pc.sent('chat_picture').last['thumb'], isNot(true));
    expect(find.byTooltip('Share or save'), findsOneWidget);
    await _close(t);
  });

  testWidgets('a crewmate says its file limit from the computer and takes a '
      'file with no words', (t) async {
    final pc = await _pump(
      t,
      ChatScreen.crewmate(device: _mac, crewmateId: 'c1'),
      _computer(
        caps: ['one_agent', 'crew', 'crew_files'],
        info: {
          'limits': {'crew_file_bytes': 7 * 1024 * 1024, 'crew_files': 3},
        },
        more: {
          'crewmate_list': (_) => const Answer({
            'crewmates': [
              {
                'id': 'c1',
                'name': 'Reviewer',
                'agent': 'claude',
                'state': 'idle',
              },
            ],
          }),
          'crewmate_tasks': (_) => const Answer({'tasks': <Object>[]}),
          'crewmate_task': (_) => const Answer({'task': 't1'}),
        },
      ),
      overrides: [attachPortProvider.overrideWithValue(const _Files())],
    );
    await t.tap(find.bySemanticsLabel('Add'));
    await _settle(t);
    expect(find.textContaining('Up to 3 files, 7 MB each'), findsOneWidget);
    await t.tap(find.text('Choose a file'));
    await _settle(t);
    await t.tap(find.byTooltip('Send message'));
    await _settle(t);
    final task = pc.sent('crewmate_task').single;
    expect(task['prompt'], 'Look at the attached files.');
    expect((task['attachments'] as List).single['name'], 'notes.txt');
    await _close(t);
  });

  testWidgets('a crewmate\'s queued task is a card that can be removed', (
    t,
  ) async {
    final pc = await _pump(
      t,
      ChatScreen.crewmate(device: _mac, crewmateId: 'c1'),
      _computer(
        more: {
          'crewmate_list': (_) => const Answer({
            'crewmates': [
              {
                'id': 'c1',
                'name': 'Reviewer',
                'agent': 'claude',
                'state': 'working',
                'queued': 1,
              },
            ],
          }),
          'crewmate_tasks': (_) => const Answer({
            'tasks': [
              {
                'id': 'r1',
                'ts': 0,
                'source': 'mobile',
                'prompt': 'fix the footer',
                'state': 'running',
              },
              {
                'id': 'q1',
                'ts': 1,
                'source': 'mobile',
                'prompt': 'then the docs',
                'state': 'queued',
              },
            ],
          }),
          'crewmate_cancel': (_) => const Answer(<String, Object?>{}),
        },
      ),
    );
    await t.tap(find.byTooltip('Delete'));
    await _settle(t);
    expect(pc.sent('crewmate_cancel').single['task'], 'q1');
    await _close(t);
  });

  testWidgets('a queued task that only looks still only looks after an edit', (
    t,
  ) async {
    final pc = await _pump(
      t,
      ChatScreen.crewmate(device: _mac, crewmateId: 'c1'),
      _computer(
        more: {
          'crewmate_list': (_) => const Answer({
            'crewmates': [
              {
                'id': 'c1',
                'name': 'Reviewer',
                'agent': 'claude',
                'state': 'working',
              },
            ],
          }),
          'crewmate_tasks': (_) => const Answer({
            'tasks': [
              {
                'id': 'q1',
                'ts': 1,
                'source': 'mobile',
                'prompt': 'then the docs',
                'state': 'queued',
                'read_only': true,
              },
              {'id': 'r1', 'ts': 0, 'prompt': 'x', 'state': 'running'},
            ],
          }),
          'crewmate_cancel': (_) => const Answer(<String, Object?>{}),
          'crewmate_task': (_) => const Answer({'task': 't2'}),
        },
      ),
    );
    await t.tap(find.byTooltip('Edit'));
    await _settle(t);
    await t.enterText(find.byType(TextField).last, 'then the README');
    await t.tap(find.text('Send'));
    await _settle(t);
    final again = pc.sent('crewmate_task').single;
    expect((again['prompt'], again['read_only']), ('then the README', true));
    await _close(t);
  });

  testWidgets('a text file sent with a task opens and can be shared', (
    t,
  ) async {
    await _pump(
      t,
      ChatScreen.crewmate(device: _mac, crewmateId: 'c1'),
      _computer(
        more: {
          'crewmate_list': (_) => const Answer({
            'crewmates': [
              {
                'id': 'c1',
                'name': 'Reviewer',
                'agent': 'claude',
                'state': 'idle',
              },
            ],
          }),
          'crewmate_tasks': (_) => const Answer({
            'tasks': [
              {
                'id': 'd1',
                'ts': 1,
                'prompt': 'read it',
                'state': 'done',
                'attachments': [
                  {'name': 'notes.txt', 'mime': 'text/plain', 'bytes_len': 5},
                ],
              },
            ],
          }),
          'crewmate_attachment': (_) => Answer({
            'data_b64': base64.encode(utf8.encode('hello')),
            'mime': 'text/plain',
            'last': true,
          }),
        },
      ),
    );
    await t.tap(find.text('notes.txt'));
    await _settle(t);
    expect(find.text('hello'), findsOneWidget);
    expect(find.byTooltip('Share or save'), findsOneWidget);
    await _close(t);
  });

  testWidgets('an ended agent never asks for the person', (t) async {
    expect(
      agentNeedsYou(
        const AgentStatus(
          state: 'blocked',
          agent: 'claude',
          updatedAt: 1,
          stateStartedAt: 1,
          ended: true,
        ),
      ),
      false,
    );
  });

  testWidgets('an approval says what the command risks, anywhere in it', (
    t,
  ) async {
    await _pump(
      t,
      ChatScreen.chat(device: _mac, conversation: 'k'),
      _computer(more: _chat(asks: [_approval('bun run build && rm -rf dist')])),
    );
    expect(
      find.text('This deletes files. They do not go to the trash.'),
      findsOneWidget,
    );
    await _close(t);
  });

  testWidgets('a written yes allows; it is not left as a message', (t) async {
    final pc = await _pump(
      t,
      ChatScreen.chat(device: _mac, conversation: 'k'),
      _computer(more: _chat(asks: [_approval('bun test')])),
    );
    await _say(t, 'yes');
    expect(pc.sent('chat_answer').single['answer'], {'allow': true});
    expect(pc.sent('chat_send'), isEmpty);
    await _close(t);
  });

  testWidgets('"yes, but" answers nothing and asks for the button', (t) async {
    final pc = await _pump(
      t,
      ChatScreen.chat(device: _mac, conversation: 'k'),
      _computer(more: _chat(asks: [_approval('bun test')])),
    );
    await _say(t, 'yes, but only the unit ones');
    expect(pc.sent('chat_answer'), isEmpty);
    expect(pc.sent('chat_send'), isEmpty);
    expect(find.textContaining('press Allow'), findsOneWidget);
    expect(find.text('yes, but only the unit ones'), findsOneWidget);
    await _close(t);
  });
}
