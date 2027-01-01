// One agent on every surface, against hostd's own payloads (`test/fixtures/chat_*.json`, `agents_overview_chats.json`,
// written by `crates/atlas-host/src/chat/tests_one_agent.rs`): the list, the chat, what is sent and what survives.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/protocol/host_refusal_text.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/push/push_payload.dart';
import 'package:atlas_mobile/core/push/push_tap.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/chat/attach.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/chat/thread_feed.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

dynamic _fixture(String name) =>
    jsonDecode(File('test/fixtures/$name.json').readAsStringSync());

Map<String, dynamic> _open() => (_fixture('chat_open') as Map).cast();
String get _conversation => _open()['conversation'] as String;

/// hostd's `chat_since` lines of the parent chat only (the fixture also holds another conversation's question).
List<Map<String, dynamic>> _lines() => [
  for (final e in (_fixture('chat_since') as Map)['events'] as List)
    if ((e as Map)['conversation'] == _conversation) e.cast<String, dynamic>(),
];

Map<String, Script> _chat({
  Map<String, dynamic> Function()? view,
  List<String> scopes = const ['read', 'act', 'approve'],
  List<Map<String, dynamic>>? lines,
}) => {
  'info': (_) => Answer({
    'proto': kAppProto,
    'caps': ['mobile', 'one_agent', 'push_wants', 'crew'],
    'scopes': scopes,
    'version': '1.0.0',
  }),
  'push_wants': (_) => const Answer(<String, Object?>{}),
  'chat_open': (_) => Answer(view?.call() ?? _open()),
  'chat_since': (args) {
    final all = lines ?? _lines();
    final seq = (args['seq'] as num?)?.toInt() ?? 0;
    return Answer({
      'gen': all.first['gen'],
      'seq': all.last['seq'],
      'events': [
        for (final e in all)
          if ((e['seq'] as int? ?? 0) > seq) e,
      ],
      'more': false,
      'truncated': false,
    });
  },
};

Future<void> _pump(
  WidgetTester t,
  Widget screen,
  ScriptedComputer pc, {
  List<Override> overrides = const [],
  Locale? locale,
}) async {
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
        theme: atlasTheme(),
        locale: locale,
        localizationsDelegates: atlasLocalizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: screen,
      ),
    ),
  );
  await _settle(t);
}

Future<void> _settle(WidgetTester t, [int frames = 12]) async {
  for (var i = 0; i < frames; i++) {
    await t.pump(const Duration(milliseconds: 100));
  }
}

Future<void> _close(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 40));
}

void main() {
  group('what hostd says', () {
    test(
      'a chat\'s lines fold into its turn, its helper and its waiting card',
      () {
        final state = ChatThreadState();
        for (final line in _lines()) {
          expect(
            state.apply(line),
            isTrue,
            reason: 'no line is missing: $line',
          );
        }
        final turn = state.turns.first;
        expect(turn.prompt!.clientId, 'm1');
        expect(turn.prompt!.pictures, hasLength(1));
        expect(cutFiles(turn.prompt!.text).text, 'go');
        expect(cutFiles(turn.prompt!.text).files, ['notes of today.txt']);
        expect(turn.run.rows.map((r) => r.tool), contains('Bash'));
        expect(state.sends['m1'], 'read');
      },
    );

    test('the open view says what can be done and what waits', () {
      final state = ChatThreadState()..view(_open());
      expect(state.asks.values.single.question, isFalse);
      expect(state.asks.values.single.rules, ['Bash(touch made.txt)']);
      expect(state.queue.items.single.text, 'and then?');
      expect(state.options.models.map((m) => m.id), ['default', 'opus']);
    });

    test('a line that skips asks for what is missing', () {
      final state = ChatThreadState();
      final lines = _lines();
      expect(state.apply(lines.first), isTrue);
      expect(state.apply(lines[2]), isFalse);
      expect(state.seq, lines.first['seq']);
    });

    test('text being written is put back together by its offset', () {
      final state = ChatThreadState();
      Map<String, dynamic> piece(int offset, String text) => {
        'ev': 'chat_text',
        'turn': 't',
        'message_id': 'a',
        'offset': offset,
        'text': text,
      };
      expect(state.apply(piece(0, 'Olá ')), isTrue);
      expect(state.apply(piece(4, 'mundo')), isTrue);
      expect(state.turns.single.live['a'], 'Olá mundo');
      // A piece that starts past what is held was lost on the way.
      expect(state.apply(piece(99, 'x')), isFalse);
    });

    test('every refusal of the fixture is worded in the app\'s language', () {
      final pt = lookupAppLocalizations(const Locale('pt'));
      for (final r in _fixture('chat_refusals') as List) {
        final reply = ((r as Map)['reply'] as Map).cast<String, dynamic>();
        final words = hostRefusalText(
          pt,
          HostRefusal.fromReply(reply),
          where: 'Mac',
        );
        expect(words, isNot(reply['error']), reason: '${reply['code']}');
      }
    });

    test('files are written after the words as every client writes them', () {
      expect(
        withFiles('see', ['/a/b.txt', '/a/c d.txt']),
        'see\n\n@/a/b.txt\n@"/a/c d.txt"',
      );
      expect(cutFiles(withFiles('', ['/a/b.txt'])).files, ['b.txt']);
      // A mention that is not a whole path stays words.
      expect(cutFiles('ask\n@changes').text, 'ask\n@changes');
    });
  });

  group('the chat', () {
    ChatScreen screen() =>
        ChatScreen.chat(device: _mac, conversation: _conversation);

    testWidgets('shows what was said, the file by name and the approval', (
      t,
    ) async {
      // As hostd is while the turn waits: what is queued has not started.
      final pc = ScriptedComputer(
        _chat(lines: _lines().where((e) => e['turn'] == 'm1').toList()),
      );
      pc.scripts['chat_answer'] = (_) => const Answer(<String, Object?>{});
      await _pump(t, screen(), pc);

      expect(find.text('Marina'), findsOneWidget);
      expect(find.text('go'), findsOneWidget);
      expect(find.text('notes of today.txt'), findsOneWidget);
      expect(find.textContaining('touch made.txt'), findsWidgets);
      expect(find.text('and then?'), findsOneWidget, reason: 'the queue');
      expect(pc.sent('chat_open').single['peek'], isTrue);

      await t.tap(find.text('Allow'));
      await _settle(t);
      final answer = pc.sent('chat_answer').single;
      expect(answer['answer'], {'allow': true});
      expect(answer['conversation'], _conversation);
      await _close(t);
    });

    testWidgets('a view-only phone gets no dead buttons and is told why', (
      t,
    ) async {
      final pc = ScriptedComputer(_chat(scopes: const ['read']));
      await _pump(t, screen(), pc);

      expect(find.text('Allow'), findsNothing);
      expect(find.text('Deny'), findsNothing);
      expect(find.textContaining('not approve'), findsOneWidget);
      expect(find.textContaining('look only'), findsOneWidget);
      expect(t.widget<TextField>(find.byType(TextField)).enabled, isFalse);
      expect(find.byTooltip('Model and permissions'), findsNothing);
      await _close(t);
    });

    testWidgets('a chat a terminal holds says so and can be taken back', (
      t,
    ) async {
      var released = true;
      final pc = ScriptedComputer(
        _chat(view: () => {..._open(), 'released': released, 'asks': []}),
      );
      await _pump(t, screen(), pc);
      expect(find.textContaining('A terminal'), findsOneWidget);
      released = false;
      await t.tap(find.text('Take it back'));
      await _settle(t);
      expect(
        pc.sent('chat_open').where((a) => a['peek'] != true),
        hasLength(1),
      );
      expect(find.textContaining('A terminal'), findsNothing);
      await _close(t);
    });

    testWidgets(
      'a message while it works joins the turn where the engine can',
      (t) async {
        final pc = ScriptedComputer(_chat());
        pc.scripts['chat_steer'] = (_) => const Answer(<String, Object?>{});
        await _pump(t, screen(), pc);
        await t.enterText(find.byType(TextField), 'also the tests');
        await t.pump();
        await t.pump(const Duration(seconds: 1));
        await t.tap(find.byTooltip('Steer'));
        await _settle(t);
        expect(pc.sent('chat_steer').single['text'], 'also the tests');
        expect(pc.sent('chat_send'), isEmpty);
        await _close(t);
      },
    );

    testWidgets('what is typed survives leaving the chat', (t) async {
      final pc = ScriptedComputer(_chat());
      final key = GlobalKey<NavigatorState>();
      await _pump(
        t,
        Navigator(
          key: key,
          onGenerateRoute: (_) =>
              MaterialPageRoute<void>(builder: (_) => const SizedBox.shrink()),
        ),
        pc,
      );
      Future<void> open() async {
        unawaited(
          key.currentState!.push(
            MaterialPageRoute<void>(builder: (_) => screen()),
          ),
        );
        await _settle(t);
      }

      await open();
      await t.enterText(find.byType(TextField), 'half a thought');
      await t.pump();
      key.currentState!.pop();
      await _settle(t);
      await open();
      expect(
        t.widget<TextField>(find.byType(TextField)).controller!.text,
        'half a thought',
      );
      await _close(t);
    });

    testWidgets('the menu edits the profile and makes a crewmate of the chat', (
      t,
    ) async {
      final pc = ScriptedComputer(
        _chat(view: () => {..._open(), 'asks': [], 'queue': {}}),
      );
      pc.scripts['chat_profile'] = (_) => const Answer(<String, Object?>{});
      pc.scripts['chat_to_crewmate'] = (_) =>
          const Answer.refused('no', code: 'chat.unsupported');
      await _pump(t, screen(), pc);
      Future<void> pick(String item) async {
        await t.tap(find.byTooltip('Chat menu'));
        await _settle(t);
        await t.tap(find.text(item).last);
        await _settle(t);
      }

      await pick('Profile');
      await t.enterText(find.widgetWithText(TextField, 'Name'), 'Nina');
      await t.ensureVisible(find.text('Save'));
      await t.tap(find.text('Save'));
      await _settle(t);
      final profile = pc.sent('chat_profile').single;
      expect(profile['name'], 'Nina');
      expect(profile['instructions'], 'Be brief.');
      expect(profile['conversation'], _conversation);

      await pick('Make it a crewmate');
      final make = find.widgetWithText(FilledButton, 'Make it a crewmate');
      await t.ensureVisible(make);
      await t.tap(make);
      await _settle(t);
      expect(pc.sent('chat_to_crewmate').single['name'], 'Marina');
      // Refused: the sheet stays and says why.
      expect(find.textContaining('cannot do that'), findsOneWidget);
      await _close(t);
    });

    testWidgets('a long thread builds only what is near the screen, and older '
        'messages are asked for by their number', (t) async {
      final all = [
        for (var i = 1; i <= 400; i++)
          {
            'ev': 'chat_run',
            'conversation': _conversation,
            'turn': 't$i',
            'seq': i,
            'gen': 1,
            'ts': 1,
            'event': {'type': 'phase', 'phase': 'running'},
            'prompt': {'client_id': 't$i', 'text': 'message $i'},
          },
      ];
      final pc = ScriptedComputer(
        _chat(view: () => {..._open(), 'asks': [], 'queue': {}}),
      );
      pc.scripts['chat_since'] = (args) {
        final before = args['before'] as int?;
        final events = before == null ? all.sublist(200) : all.sublist(0, 200);
        return Answer({
          'gen': 1,
          'seq': 400,
          'events': events,
          'first_seq': events.first['seq'],
          'more': before == null,
        });
      };
      await _pump(t, screen(), pc);
      expect(find.text('message 400'), findsOneWidget);
      expect(find.textContaining('message ').evaluate().length, lessThan(40));

      final list = find.byType(ListView).first;
      // No tap: nearing the oldest message held reads the ones before it.
      for (
        var i = 0;
        i < 60 && !pc.sent('chat_since').any((a) => a.containsKey('before'));
        i++
      ) {
        await t.fling(list, const Offset(0, 900), 8000);
        await _settle(t, 8);
      }
      expect(pc.sent('chat_since').last['before'], 201);
      expect(find.text('Load older messages'), findsNothing);
      await _close(t);
    });

    testWidgets('a very long message is drawn without overflow', (t) async {
      final pc = ScriptedComputer(
        _chat(
          view: () => {..._open(), 'asks': [], 'queue': {}},
          lines: [
            {
              'ev': 'chat_run',
              'conversation': _conversation,
              'turn': 't',
              'seq': 1,
              'gen': 1,
              'ts': 1,
              'event': {'type': 'phase', 'phase': 'running'},
              'prompt': {
                'client_id': 't',
                'text': List.filled(2000, 'word').join(' '),
              },
            },
          ],
        ),
      );
      await _pump(t, screen(), pc);
      expect(t.takeException(), isNull);
      await _close(t);
    });
  });

  group('sending', () {
    TestWidgetsFlutterBinding.ensureInitialized();
    late Directory dir;
    setUp(() => dir = Directory.systemTemp.createTempSync('outbox'));
    tearDown(() => dir.deleteSync(recursive: true));

    const key = (kind: TargetKind.chat, node: 'mac-1', id: 'c1');

    /// An app on [pc]; `up` false: the computer cannot be reached.
    ProviderContainer app(
      ScriptedComputer Function() pc, {
      bool Function()? up,
    }) {
      final container = ProviderContainer(
        overrides: [
          macStorageProvider.overrideWithValue(DemoStorage([_mac])),
          transportFactoryProvider.overrideWithValue((_, _) async {
            if (!(up?.call() ?? true)) throw Exception('away');
            return pc();
          }),
          permissionsProvider.overrideWithValue(FakePermissions()),
          outboxDirProvider.overrideWith((_) async => dir),
        ],
      );
      addTearDown(container.dispose);
      return container;
    }

    ScriptedComputer computer(Map<String, Script> scripts) => ScriptedComputer({
      'info': (_) => const Answer({'proto': kAppProto, 'caps': <String>[]}),
      ...scripts,
    });

    Future<void> until(bool Function() done) async {
      for (var i = 0; i < 400 && !done(); i++) {
        await Future<void>.delayed(const Duration(milliseconds: 25));
      }
      expect(done(), isTrue);
    }

    Outgoing message(String text, [List<Attachment> files = const []]) =>
        Outgoing(id: newClientId(), to: key, text: text, files: files);

    test(
      'offline, a message waits, survives the app being killed, and goes once',
      () async {
        var up = false;
        final pc = computer({
          'chat_send': (_) => const Answer(<String, Object?>{}),
        });
        final first = app(() => pc, up: () => up);
        final outbox = first.read(outboxProvider.notifier);
        await outbox.ready;
        final file = outbox.keep(
          name: 'n.txt',
          mime: 'application/octet-stream',
          image: false,
          bytes: Uint8List.fromList(utf8.encode('notes')),
        );
        await outbox.add(_mac, message('hello', [file]));
        await until(
          () => first.read(outboxProvider).single.state == SendState.waiting,
        );
        final id = first.read(outboxProvider).single.id;
        first.dispose();
        expect(pc.sent('chat_send'), isEmpty);

        // The app starts again with the computer back.
        up = true;
        pc.scripts['chat_file_put'] = (_) =>
            const Answer({'path': '/h/files/n.txt'});
        final second = app(() => pc);
        second.read(outboxProvider);
        await until(
          () =>
              second.read(outboxProvider).isEmpty &&
              pc.sent('chat_send').isNotEmpty,
        );
        final sent = pc.sent('chat_send').single;
        expect(sent['client_id'], id);
        expect(sent['text'], 'hello\n\n@/h/files/n.txt');
        expect(
          utf8.decode(
            base64.decode(pc.sent('chat_file_put').single['data'] as String),
          ),
          'notes',
        );
      },
    );

    test('the copies are found again where the app\'s folder moved, and a lost one fails the send', () async {
      var up = false;
      final pc = computer({
        'chat_file_put': (_) => const Answer({'path': '/h/n.txt'}),
        'chat_send': (_) => const Answer(<String, Object?>{}),
      });
      final first = app(() => pc, up: () => up);
      final outbox = first.read(outboxProvider.notifier);
      await outbox.ready;
      Attachment kept(String name) => outbox.keep(
        name: name,
        mime: 'application/octet-stream',
        image: false,
        bytes: Uint8List.fromList([1]),
      );
      final gone = kept('gone.txt');
      await outbox.add(_mac, message('moved', [kept('n.txt')]));
      await outbox.add(_mac, message('lost', [gone]));
      first.dispose();
      File(gone.path!).deleteSync();
      // An update of the app: the same folder under another path.
      dir = dir.renameSync('${dir.path}-updated');

      up = true;
      final second = app(() => pc);
      second.read(outboxProvider);
      await until(
        () =>
            second.read(outboxProvider).any((o) => o.state == SendState.failed),
      );
      expect(pc.sent('chat_send').single['text'], 'moved\n\n@/h/n.txt');
      expect(second.read(outboxProvider).single.text, 'lost');
    });

    test(
      'a link lost in the middle of a send sends it again with the same id',
      () async {
        late ScriptedComputer pc;
        var drop = true;
        final sends = <Object?>[];
        ScriptedComputer dial() => pc = computer({
          'chat_send': (args) async {
            sends.add(args['client_id']);
            if (!drop) return const Answer(<String, Object?>{});
            drop = false;
            // The link dies before the reply.
            unawaited(pc.close());
            return Completer<Answer>().future;
          },
        });
        final container = app(dial);
        await container
            .read(outboxProvider.notifier)
            .add(_mac, message('once'));
        await until(() => container.read(outboxProvider).isEmpty);
        expect(sends, hasLength(2));
        expect(sends.toSet(), hasLength(1));
      },
    );

    test(
      'a link lost in the middle of an upload sends the file whole, once',
      () async {
        late ScriptedComputer pc;
        var drop = true;
        final pieces = <(Object?, Object?)>[];
        final sends = <Map<String, dynamic>>[];
        ScriptedComputer dial() => pc = computer({
          'chat_file_put': (args) async {
            pieces.add((args['upload'], args['seq']));
            if (drop && args['seq'] == 1) {
              drop = false;
              unawaited(pc.close());
              return Completer<Answer>().future;
            }
            return Answer(args['last'] == true ? {'path': '/h/big.bin'} : null);
          },
          'chat_send': (args) {
            sends.add(args);
            return const Answer(<String, Object?>{});
          },
        });
        final container = app(dial);
        final outbox = container.read(outboxProvider.notifier);
        await outbox.ready;
        final file = outbox.keep(
          name: 'big.bin',
          mime: 'application/octet-stream',
          image: false,
          bytes: Uint8List(700 * 1024),
        );
        await outbox.add(_mac, message('here', [file]));
        await until(() => container.read(outboxProvider).isEmpty);
        // A new upload from its first piece: hostd takes pieces only in order.
        expect(pieces.map((p) => p.$2), [0, 1, 0, 1]);
        expect(pieces[2].$1, isNot(pieces[0].$1));
        expect(sends.single['text'], 'here\n\n@/h/big.bin');
      },
    );

    test(
      'a notification about a chat finds it on the computer that has it',
      () async {
        final pc = computer({
          'chat_list': (_) => const Answer({
            'chats': [
              {'conversation': 'c9'},
            ],
          }),
        });
        final container = app(() => pc);
        final found = await resolvePushTarget(
          container,
          const PushPayload(kind: PushKind.agentNeedsYou, pane: 'chat:c9'),
        );
        final target = (found as PushFound).target;
        expect(target.conversation, 'c9');
        expect(target.device.nodeId, 'mac-1');
        expect(
          await resolvePushTarget(
            container,
            const PushPayload(kind: PushKind.agentDone, pane: 'chat:gone'),
          ),
          isA<PushGone>(),
        );
      },
    );

    test('a refused message stays with its reason, and what was written after it waits', () async {
      final pc = computer({
        'chat_send': (_) => const Answer.refused(
          'a terminal has this session',
          code: 'chat.released',
        ),
      });
      final container = app(() => pc);
      final outbox = container.read(outboxProvider.notifier);
      await outbox.add(_mac, message('first'));
      await outbox.add(_mac, message('second'));
      await until(
        () => container.read(outboxProvider).first.state == SendState.failed,
      );
      final all = container.read(outboxProvider);
      expect(all.first.state, SendState.failed);
      expect(all.first.refusal!.code, 'chat.released');
      expect(pc.sent('chat_send'), hasLength(1));
    });

    test('a picture goes in pieces and is named by its hash', () async {
      final pc = computer({
        'chat_picture_put': (args) =>
            Answer(args['last'] == true ? {'hash': 'abc'} : null),
        'chat_send': (_) => const Answer(<String, Object?>{}),
      });
      final container = app(() => pc);
      final outbox = container.read(outboxProvider.notifier);
      await outbox.ready;
      final picture = outbox.keep(
        name: 'p.png',
        mime: 'image/png',
        image: true,
        bytes: Uint8List(700 * 1024),
      );
      await outbox.add(_mac, message('', [picture]));
      await until(() => container.read(outboxProvider).isEmpty);
      expect(pc.sent('chat_picture_put').map((a) => (a['seq'], a['last'])), [
        (0, false),
        (1, true),
      ]);
      expect(pc.sent('chat_send').single['images'], [
        {'mime': 'image/png', 'hash': 'abc'},
      ]);
      expect(
        File(picture.path!).existsSync(),
        isFalse,
        reason: 'the copy is gone once it arrived',
      );
    });
  });

  group('attaching', () {
    test('a file over the limit, an empty one and a HEIC are refused with their name', () async {
      final container = ProviderContainer(
        overrides: [outboxDirProvider.overrideWith((_) async => null)],
      );
      addTearDown(container.dispose);
      final outbox = container.read(outboxProvider.notifier);
      await outbox.ready;
      final held = <Attachment>[];
      final intake = AttachIntake(
        lookupAppLocalizations(const Locale('en')),
        outbox,
        held,
        maxPictures: 4,
      );
      intake.files([
        const PickedFile('huge.bin', size: maxFileBytes + 1),
        PickedFile('void.txt', bytes: Uint8List(0), size: 0),
        const PickedFile('IMG_1.HEIC', size: 10),
        PickedFile('ok.pdf', bytes: Uint8List(10), size: 10),
      ]);
      expect(held.map((a) => a.name), ['ok.pdf']);
      for (final name in ['huge.bin', 'void.txt', 'IMG_1.HEIC']) {
        expect(intake.error, contains(name));
      }
    });
  });

  group('the agents list', () {
    testWidgets(
      'chats are listed with their helpers under them, and open the chat',
      (t) async {
        final pc = ScriptedComputer({
          ..._chat(),
          'agents_overview': (args) {
            expect(args['chats'], isTrue);
            return Answer(_fixture('agents_overview_chats'));
          },
          'agent_status_all': (_) =>
              const Answer({'panes': <String, Object?>{}}),
          'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
          'crew_servers': (_) => const Answer({'servers': <Object>[]}),
        });
        await _pump(t, const AgentsScreen(), pc);
        expect(find.text('Marina'), findsOneWidget);
        // The helper waits for an approval: its family is open, and says so.
        expect(find.byTooltip(RegExp('^Helpers: 1')), findsOneWidget);

        await t.tap(find.text('Marina'));
        await _settle(t);
        expect(find.byType(ChatScreen), findsOneWidget);
        await _close(t);
      },
    );

    testWidgets(
      'with nothing running it says which computer answered and offers to start',
      (t) async {
        final pc = ScriptedComputer({
          ..._chat(),
          'agents_overview': (_) =>
              const Answer({'rev': '1', 'agents': <Object>[]}),
          'agent_status_all': (_) =>
              const Answer({'panes': <String, Object?>{}}),
          'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
          'crew_servers': (_) => const Answer({'servers': <Object>[]}),
          'project_list': (_) => const Answer({
            'projects': [
              {
                'id': 'p1',
                'name': 'shop',
                'root': '/w/shop',
                'running': false,
                'services': <Object>[],
              },
            ],
          }),
          'agent_integrations': (_) => const Answer({
            'agents': [
              {
                'id': 'claude',
                'label': 'Claude Code',
                'setup': 'claude-code',
                'state': 'ok',
              },
            ],
          }),
        });
        pc.scripts['chat_send'] = (_) => const Answer(<String, Object?>{});
        await _pump(t, const AgentsScreen(), pc);
        expect(find.textContaining('Connected to Mac'), findsOneWidget);

        await t.tap(find.text('Start an agent'));
        await _settle(t);
        // The sheet's field; the list's box is under it.
        await t.enterText(find.byType(TextField).last, 'fix the footer');
        await t.tap(find.text('Start'));
        await _settle(t);
        final opened = pc.sent('chat_open').first;
        expect(opened['project'], 'p1');
        expect(opened['agent'], 'claude');
        expect(opened.containsKey('cwd'), isFalse);
        expect(pc.sent('chat_send').single['text'], 'fix the footer');
        await _close(t);
      },
    );

    testWidgets(
      'an older Atlas keeps today\'s list and says what an update brings',
      (t) async {
        final pc = ScriptedComputer({
          'info': (_) => const Answer({
            'proto': kAppProto,
            'caps': ['mobile'],
            'version': '0.9.0',
          }),
          'agent_status_all': (_) =>
              const Answer({'panes': <String, Object?>{}}),
          'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
          'crew_servers': (_) => const Answer({'servers': <Object>[]}),
        });
        await _pump(t, const AgentsScreen(), pc);
        expect(find.textContaining('Update Atlas on Mac'), findsOneWidget);
        expect(pc.sent('agents_overview'), isEmpty);
        await _close(t);
      },
    );
  });

  group('the chat, when things change elsewhere', () {
    ChatScreen screen() =>
        ChatScreen.chat(device: _mac, conversation: _conversation);
    List<Map<String, dynamic>> mine() =>
        _lines().where((e) => e['turn'] == 'm1').toList();
    Map<String, dynamic> next(Map<String, dynamic> event) => {
      'ev': 'chat_run',
      'conversation': _conversation,
      'turn': 'm1',
      'gen': mine().last['gen'],
      'seq': (mine().last['seq'] as int) + 1,
      'ts': mine().last['ts'],
      'event': event,
    };

    testWidgets('an approval answered on the computer leaves the phone', (
      t,
    ) async {
      final pc = ScriptedComputer(_chat(lines: mine()));
      await _pump(t, screen(), pc);
      expect(find.text('Allow'), findsOneWidget);
      pc.push(
        next({
          'type': 'approval_resolved',
          'req': (_open()['asks'] as List).single['id'],
          'decision': 'allow',
          'source': 'desktop',
        }),
      );
      await _settle(t);
      expect(find.text('Allow'), findsNothing);
      await _close(t);
    });

    testWidgets(
      'what was said while the app was in the background is read back',
      (t) async {
        final lines = mine();
        final pc = ScriptedComputer(
          _chat(
            view: () => {..._open(), 'asks': [], 'queue': {}},
            lines: lines,
          ),
        );
        await _pump(t, screen(), pc);
        for (final state in const [
          AppLifecycleState.inactive,
          AppLifecycleState.hidden,
          AppLifecycleState.paused,
        ]) {
          t.binding.handleAppLifecycleStateChanged(state);
        }
        lines.add(
          next({
            'type': 'message',
            'id': 'late',
            'text': 'done while you were away',
            'last': false,
          }),
        );
        for (final state in const [
          AppLifecycleState.hidden,
          AppLifecycleState.inactive,
          AppLifecycleState.resumed,
        ]) {
          t.binding.handleAppLifecycleStateChanged(state);
        }
        await _settle(t);
        expect(
          find.textContaining('done while you were away', findRichText: true),
          findsOneWidget,
        );
        await _close(t);
      },
    );

    testWidgets('a chat that is gone says so', (t) async {
      final pc = ScriptedComputer({
        ..._chat(),
        'chat_since': (_) => const Answer.refused(
          'there is no such chat',
          code: 'chat.unknown_conversation',
        ),
      });
      await _pump(t, screen(), pc);
      expect(find.textContaining('no longer exists'), findsOneWidget);
      await _close(t);
    });

    testWidgets(
      'a small phone with large text and the keyboard up does not overflow',
      (t) async {
        t.view.physicalSize = const Size(320, 568);
        t.view.devicePixelRatio = 1;
        t.view.viewInsets = const FakeViewPadding(bottom: 260);
        addTearDown(t.view.reset);
        t.platformDispatcher.textScaleFactorTestValue = 2;
        addTearDown(t.platformDispatcher.clearAllTestValues);
        final pc = ScriptedComputer(_chat(lines: mine()));
        await _pump(t, screen(), pc);
        await t.binding.setSurfaceSize(const Size(320, 568));
        await _settle(t);
        expect(find.byType(TextField), findsWidgets);
        await _close(t);
      },
    );
  });

  test('a push that skips a line reads the missing ones', () async {
    final pc = ScriptedComputer(_chat());
    final mux = Multiplexer(pc);
    addTearDown(mux.close);
    final feed = ChatFeed(_conversation, () => mux);
    addTearDown(feed.dispose);
    await feed.load();
    final seq = feed.state.seq;
    final reads = pc.sent('chat_since').length;
    feed.push({..._lines().last, 'seq': seq + 5});
    await pumpEventQueue();
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(pc.sent('chat_since').length, reads + 1);
    expect(pc.sent('chat_since').last['seq'], seq);
  });
}
