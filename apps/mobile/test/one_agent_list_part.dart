part of 'one_agent_test.dart';

/// The rest of the file's tests: attaching, the list, and changes from elsewhere.
void _attachingAndTheList() {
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
