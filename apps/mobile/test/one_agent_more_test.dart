// Attachments by kind of agent, with and without what the computer says it can take; view-only phones; a crew
// server behind a computer; an agent that ends while its chat is open; a crewmate made from a chat; questions.

import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/chat/attach.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

class _Files extends AttachPort {
  const _Files(this.picked);
  final List<PickedFile> picked;
  @override
  Future<List<PickedFile>> files() async => picked;
}

final _notes = PickedFile(
  'notes.txt',
  bytes: Uint8List.fromList(utf8.encode('notes')),
  size: 5,
);

Map<String, Script> _computer({
  List<String> caps = const [],
  List<String> scopes = const ['read', 'act', 'approve'],
  Map<String, Script> more = const {},
}) => {
  'info': (_) => Answer({
    'proto': kAppProto,
    'caps': ['mobile', 'crew', 'push_wants', ...caps],
    'scopes': scopes,
    'version': '1.0.0',
  }),
  'push_wants': (_) => const Answer(<String, Object?>{}),
  'crew_servers': (_) => const Answer({'servers': <Object>[]}),
  ...more,
};

Map<String, Script> _terminal({String state = 'done', String? ask}) => {
  'agent_status_all': (_) => Answer({
    'panes': {
      'p1': {
        'state': state,
        'agent': 'claude',
        'updated_at': 1,
        'state_started_at': 1,
        'last_message': ?ask,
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

Map<String, Object?> _crewmate({bool fromChat = false}) => {
  'crewmates': [
    {
      'id': 'c1',
      'name': 'Reviewer',
      'role': 'Reviews',
      'agent': 'claude',
      'state': 'idle',
      'from_chat': ?(fromChat ? 'conv-1' : null),
    },
  ],
};

Map<String, Script> _crew({bool fromChat = false}) => {
  'crewmate_list': (_) => Answer(_crewmate(fromChat: fromChat)),
  'crewmate_tasks': (_) => const Answer({'tasks': <Object>[]}),
  'crewmate_task': (_) => const Answer({'task': 't1'}),
};

ChatScreen _pane({String state = 'done'}) => ChatScreen.terminal(
  device: _mac,
  paneKey: 'p1',
  initial: AgentStatus(
    state: state,
    agent: 'claude',
    updatedAt: 1,
    stateStartedAt: 1,
  ),
  title: 'agent',
);

ChatScreen _mate() => ChatScreen.crewmate(device: _mac, crewmateId: 'c1');

Future<void> _settle(WidgetTester t, [int frames = 12]) async {
  for (var i = 0; i < frames; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

Future<void> _pump(
  WidgetTester t,
  Widget screen,
  ScriptedComputer pc, {
  List<Override> overrides = const [],
  Size size = const Size(390, 800),
}) async {
  await t.binding.setSurfaceSize(size);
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
        theme: atlasTheme(),
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: screen,
      ),
    ),
  );
  await _settle(t);
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

Future<void> _pickFile(WidgetTester t) async {
  await t.tap(find.bySemanticsLabel('Attach image'));
  await _settle(t);
  await t.tap(find.text('Choose a file'));
  await _settle(t);
}

Future<void> _write(WidgetTester t, String words) async {
  await t.enterText(find.byType(TextField), words);
  await t.pump();
  await t.pump(const Duration(seconds: 1));
}

List<Override> _files(List<PickedFile> picked) => [
  attachPortProvider.overrideWithValue(_Files(picked)),
];

void main() {
  testWidgets('a terminal agent gets a file as a path, and the chip says so', (
    t,
  ) async {
    final pc = ScriptedComputer(
      _computer(
        caps: ['pane_files'],
        more: {
          ..._terminal(),
          'pane_file_put': (a) =>
              Answer(a['last'] == true ? {'path': '/tmp/notes.txt'} : null),
          'agent_send': (_) => const Answer(<String, Object?>{}),
        },
      ),
    );
    await _pump(t, _pane(), pc, overrides: _files([_notes]));
    await _pickFile(t);
    expect(find.text('notes.txt'), findsOneWidget);
    expect(find.text('Sent as a file path'), findsOneWidget);
    await _write(t, 'read this');
    await t.tap(find.byTooltip('Send message'));
    await _settle(t);
    final put = pc.sent('pane_file_put').single;
    expect(put['pane'], 'p1');
    expect(put['name'], 'notes.txt');
    expect(
      pc.sent('agent_send').single['text'],
      'read this\n\n@/tmp/notes.txt',
    );
    await _close(t);
  });

  testWidgets(
    'an older Atlas says at the pick that a terminal takes text only',
    (t) async {
      final pc = ScriptedComputer(_computer(more: _terminal()));
      await _pump(t, _pane(), pc, overrides: _files([_notes]));
      await _pickFile(t);
      expect(find.textContaining('only takes text'), findsOneWidget);
      expect(find.textContaining('Update Atlas there'), findsOneWidget);
      expect(find.text('notes.txt'), findsNothing);
      await _close(t);
    },
  );

  testWidgets('a crewmate takes any file where its server says so', (t) async {
    final pc = ScriptedComputer(_computer(caps: ['crew_files'], more: _crew()));
    await _pump(t, _mate(), pc, overrides: _files([_notes]));
    await _pickFile(t);
    expect(find.text('notes.txt'), findsOneWidget);
    await _write(t, 'read this');
    await t.tap(find.byTooltip('Send message'));
    await _settle(t);
    final sent =
        (pc.sent('crewmate_task').single['attachments'] as List).single;
    expect(sent['name'], 'notes.txt');
    expect(utf8.decode(base64.decode(sent['data_b64'] as String)), 'notes');
    await _close(t);
  });

  testWidgets(
    'an older crew server says at the pick that it takes pictures only',
    (t) async {
      final pc = ScriptedComputer(_computer(more: _crew()));
      await _pump(t, _mate(), pc, overrides: _files([_notes]));
      await _pickFile(t);
      expect(find.textContaining('only takes pictures'), findsOneWidget);
      expect(find.text('notes.txt'), findsNothing);
      await _close(t);
    },
  );

  testWidgets(
    'a view-only phone reads a terminal chat and can do nothing in it',
    (t) async {
      final pc = ScriptedComputer(
        _computer(
          scopes: ['read'],
          more: _terminal(state: 'working'),
        ),
      );
      await _pump(t, _pane(state: 'working'), pc);
      expect(find.textContaining('look only'), findsOneWidget);
      expect(t.widget<TextField>(find.byType(TextField)).enabled, isFalse);
      expect(find.byTooltip('Stop'), findsNothing);
      expect(find.byTooltip('Commands'), findsNothing);
      await _close(t);
    },
  );

  testWidgets(
    'a view-only phone reads a crewmate chat and can do nothing in it',
    (t) async {
      final pc = ScriptedComputer(
        _computer(scopes: ['read'], more: _crew(fromChat: true)),
      );
      await _pump(t, _mate(), pc);
      expect(find.textContaining('look only'), findsOneWidget);
      expect(t.widget<TextField>(find.byType(TextField)).enabled, isFalse);
      expect(find.text('Go on from where we stopped'), findsNothing);
      await _close(t);
    },
  );

  testWidgets('a crewmate made from a chat says it knows it and can go on', (
    t,
  ) async {
    final pc = ScriptedComputer(_computer(more: _crew(fromChat: true)));
    await _pump(t, _mate(), pc);
    expect(find.textContaining('I know the conversation'), findsOneWidget);
    await t.tap(find.text('Go on from where we stopped'));
    await _settle(t);
    expect(
      pc.sent('crewmate_task').single['prompt'],
      'Go on from where we stopped',
    );
    await _close(t);
  });

  testWidgets('without from_chat an empty crewmate chat is as it was', (
    t,
  ) async {
    final pc = ScriptedComputer(_computer(more: _crew()));
    await _pump(t, _mate(), pc);
    expect(find.textContaining('I know the conversation'), findsNothing);
    expect(find.text('Go on from where we stopped'), findsNothing);
    await _close(t);
  });

  testWidgets('an agent that ends while its chat is open keeps the thread and '
      'says why a message did not go', (t) async {
    final pc = ScriptedComputer(
      _computer(
        more: {
          ..._terminal(),
          'agent_send': (_) => const Answer.refused('unknown agent pane'),
        },
      ),
    );
    await _pump(t, _pane(), pc);
    // Gone: nothing about it can be read any more.
    pc.scripts['agent_history'] = (_) =>
        const Answer.refused('unknown agent pane');
    pc.push({'ev': 'agent_session', 'pane': 'p1'});
    await _write(t, 'one more thing');
    await t.tap(find.byTooltip('Send message'));
    await _settle(t);
    // The thread's own message; the header writes the title too.
    expect(
      find.descendant(
        of: find.byType(Scrollable),
        matching: find.text('look at the footer'),
      ),
      findsOneWidget,
    );
    expect(find.text('one more thing'), findsOneWidget);
    expect(find.text('Try again'), findsWidgets);
    expect(find.text('Delete'), findsOneWidget);
    await _close(t);
  });

  test(
    'an unsent message to a crew server behind a computer goes after the app '
    'starts again',
    () async {
      final dir = Directory.systemTemp.createTempSync('outbox-relay');
      addTearDown(() => dir.deleteSync(recursive: true));
      var up = false;
      final relayed = <Map<String, dynamic>>[];
      ScriptedComputer dial() => ScriptedComputer({
        'info': (_) => const Answer({'proto': kAppProto, 'caps': <String>[]}),
        'crew_servers': (_) => const Answer({
          'servers': [
            {'id': 's1', 'name': 'box'},
          ],
        }),
        'crew_call': (args) {
          if (!up) return const Answer.refused('the server did not answer');
          if (args['cmd'] == 'crewmate_task') {
            relayed.add((args['args'] as Map).cast());
          }
          return Answer(
            args['cmd'] == 'info'
                ? {'proto': kAppProto, 'caps': <String>[]}
                : <String, Object?>{},
          );
        },
      });
      ProviderContainer app({required bool online}) {
        final container = ProviderContainer(
          overrides: [
            macStorageProvider.overrideWithValue(DemoStorage([_mac])),
            transportFactoryProvider.overrideWithValue((_, _) async {
              if (!online) throw Exception('away');
              return dial();
            }),
            permissionsProvider.overrideWithValue(FakePermissions()),
            outboxDirProvider.overrideWith((_) async => dir),
          ],
        );
        addTearDown(container.dispose);
        return container;
      }

      final server = MacDevice.crew(_mac, 's1', 'box');
      final first = app(online: false);
      final outbox = first.read(outboxProvider.notifier);
      await outbox.ready;
      await outbox.add(
        server,
        Outgoing(
          id: newClientId(),
          to: (kind: TargetKind.crew, node: server.nodeId, id: 'c1'),
          text: 'ship it',
        ),
      );
      expect(first.read(outboxProvider).single.state, SendState.waiting);
      first.dispose();

      up = true;
      final second = app(online: true);
      second.read(outboxProvider);
      for (var i = 0; i < 400 && relayed.isEmpty; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 25));
      }
      expect(relayed.single['prompt'], 'ship it');
      expect(second.read(outboxProvider), isEmpty);
    },
  );

  group('a question', () {
    Map<String, Object?> view(List<Map<String, Object?>> questions) => {
      'conversation': 'k',
      'agent': 'claude',
      'cwd': '/w/shop',
      'capabilities': <String, Object?>{},
      'options': <String, Object?>{},
      'queue': {'items': <Object>[]},
      'asks': [
        {'id': 'q', 'kind': 'question', 'tool': 'Ask', 'questions': questions},
      ],
    };
    const one = {
      'id': 'a',
      'question': 'Gift cards too?',
      'options': [
        {'label': 'No'},
        {'label': 'Yes'},
      ],
    };
    ScriptedComputer pc() => ScriptedComputer(
      _computer(
        caps: ['one_agent'],
        more: {
          'chat_open': (_) => Answer(view([one])),
          'chat_since': (_) =>
              const Answer({'gen': 1, 'seq': 0, 'events': <Object>[]}),
          'chat_answer': (_) => const Answer(<String, Object?>{}),
        },
      ),
    );
    ChatScreen chat() => ChatScreen.chat(device: _mac, conversation: 'k');

    testWidgets('one with one answer is answered by the press on it', (
      t,
    ) async {
      final computer = pc();
      await _pump(t, chat(), computer);
      expect(find.byType(Checkbox), findsNothing);
      expect(
        find.byType(TextField),
        findsOneWidget,
        reason: 'one place to type',
      );
      expect(find.text('shop'), findsOneWidget, reason: 'the project, whole');
      await t.tap(find.text('Yes'));
      await _settle(t);
      expect(computer.sent('chat_answer').single['answer'], {
        'answers': {'a': 'Yes'},
      });
      await _close(t);
    });

    testWidgets('what is written in the message box answers it', (t) async {
      final computer = pc();
      await _pump(t, chat(), computer);
      await _write(t, 'only for members');
      await t.tap(find.byTooltip('Send message'));
      await _settle(t);
      expect(computer.sent('chat_answer').single['answer'], {
        'answers': {'a': 'only for members'},
      });
      expect(computer.sent('chat_send'), isEmpty);
      await _close(t);
    });
  });

  testWidgets('a waiting row says what is asked, in a short row, and is the '
      'whole press', (t) async {
    final pc = ScriptedComputer(
      _computer(
        caps: ['one_agent'],
        more: {
          'agent_status_all': (_) =>
              const Answer({'panes': <String, Object?>{}}),
          'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
          'project_list': (_) => const Answer({'projects': <Object>[]}),
          'agents_overview': (_) => const Answer({
            'rev': '1',
            'agents': [
              {
                'id': 'chat:k',
                'kind': 'chat',
                'conversation': 'k',
                'agent': 'claude',
                'title': 'Publish the price page',
                'project': 'shop',
                'state': 'blocked',
                'needs': 'approval',
                'since_ms': 1,
              },
            ],
          }),
          'chat_open': (_) => const Answer({
            'asks': [
              {
                'id': 'r',
                'kind': 'approval',
                'tool': 'Bash',
                'input': {'command': 'bun run deploy'},
              },
            ],
          }),
        },
      ),
    );
    await _pump(t, const AgentsScreen(), pc);
    expect(find.text('Bash: bun run deploy'), findsOneWidget);
    expect(find.text('Answer'), findsNothing);
    expect(t.getSize(find.byType(AgentRowTile)).height, lessThanOrEqualTo(96));
    await _close(t);
  });
}
