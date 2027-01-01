// The agents list against a computer that refuses, is slow, or says things in the middle of a read: what it has is
// never thrown away or shown as "no agents".

import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';

import 'support/demo_harness.dart';
import 'support/scripted_computer.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

Map<String, Object?> _status(String state, int at) => {
  'state': state,
  'agent': 'claude',
  'updated_at': at,
  'state_started_at': at,
};

Answer _panes(Map<String, Object?> panes) => Answer({'panes': panes});

Answer _info(List<String> caps) => Answer({
  'proto': kAppProto,
  'caps': caps,
  'scopes': ['read', 'act'],
});

Answer _overview(List<Map<String, Object?>> agents, String rev) =>
    Answer({'agents': agents, 'rev': rev});

Map<String, Object?> _chat(String id, String state) => {
  'id': 'chat:$id',
  'conversation': id,
  'kind': 'chat',
  'agent': 'claude',
  'title': id,
  'state': state,
};

ProviderContainer _phone(ScriptedComputer pc) {
  // Nothing of the demo computer's own: only what the test says.
  pc.scripts['crewmate_list'] ??= (_) =>
      const Answer({'crewmates': <Object>[]});
  pc.scripts['project_list'] ??= (_) => const Answer({'projects': <Object>[]});
  pc.scripts['agent_status_all'] ??= (_) => _panes({});
  final c = ProviderContainer(
    retry: (_, _) => null,
    overrides: [
      macStorageProvider.overrideWithValue(DemoStorage([_mac])),
      transportFactoryProvider.overrideWithValue((_, _) async => pc),
    ],
  );
  addTearDown(c.dispose);
  c.listen(computerAgentsProvider(_mac), (_, _) {});
  c.listen(agentStatusMapNotifierProvider(_mac), (_, _) {});
  return c;
}

Future<void> _wait([int ms = 100]) =>
    Future.delayed(Duration(milliseconds: ms));

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('a refused status read is an error, not "no agents"', () async {
    final pc = ScriptedComputer({
      'agent_status_all': (_) => const Answer.refused('busy'),
    });
    final c = _phone(pc);
    await _wait();
    expect(c.read(agentStatusMapNotifierProvider(_mac)).hasError, isTrue);
    expect(c.read(computerAgentsProvider(_mac)).failed, isTrue);
  });

  test(
    'what is pushed while the list is read is not lost, the newest wins',
    () async {
      final answer = Completer<Answer>();
      final pc = ScriptedComputer({'agent_status_all': (_) => answer.future});
      final c = _phone(pc);
      await _wait();
      pc.push({
        'ev': 'agent_status',
        'pane_key': 'new',
        'status': _status('working', 30),
      });
      pc.push({
        'ev': 'agent_status',
        'pane_key': 'old',
        'status': _status('done', 30),
      });
      pc.push({
        'ev': 'agent_approval',
        'pane_key': 'new',
        'request_id': 'r1',
        'tool': 'Bash',
      });
      await _wait();
      answer.complete(
        _panes({'old': _status('working', 20), 'kept': _status('idle', 10)}),
      );
      await _wait();
      final map = c.read(agentStatusMapNotifierProvider(_mac)).requireValue;
      expect(map.keys.toSet(), {'new', 'old', 'kept'});
      expect(map['old']!.state, 'done', reason: 'the push is newer');
      expect(
        c.read(agentStatusMapNotifierProvider(_mac).notifier).approvals.keys,
        ['new'],
      );
    },
  );

  test('an approval answered while it is read does not come back', () async {
    final answer = Completer<Answer>();
    final pc = ScriptedComputer({'agent_status_all': (_) => answer.future});
    final c = _phone(pc);
    c.listen(pendingApprovalNotifierProvider((_mac, 'p1')), (_, _) {});
    await _wait();
    pc.push({'ev': 'agent_approval_done', 'pane_key': 'p1'});
    await _wait();
    answer.complete(
      const Answer({
        'panes': <String, Object?>{},
        'pending_approvals': [
          {'pane_key': 'p1', 'request_id': 'r1', 'tool': 'Bash'},
        ],
      }),
    );
    await _wait();
    expect(c.read(pendingApprovalNotifierProvider((_mac, 'p1'))), isNull);
    expect(
      c.read(agentStatusMapNotifierProvider(_mac).notifier).approvals,
      isEmpty,
    );
  });

  test('chats show when the terminals could not be read', () async {
    final pc = ScriptedComputer({
      'info': (_) => _info(['one_agent']),
      'agent_status_all': (_) => const Answer.refused('busy'),
      'agents_overview': (_) => _overview([_chat('a', 'working')], '1'),
    });
    final c = _phone(pc);
    await _wait(200);
    final mine = c.read(computerAgentsProvider(_mac));
    expect(mine.rows.map((r) => r.pane), ['chat:a']);
    expect(mine.failed, isTrue);
  });

  test('a change pushed while the overview is read is read again', () async {
    final first = Completer<Answer>();
    var reads = 0;
    final pc = ScriptedComputer({
      'info': (_) => _info(['one_agent']),
      'agents_overview': (_) => ++reads == 1
          ? first.future
          : _overview([_chat('a', 'idle'), _chat('b', 'working')], '2'),
    });
    final c = _phone(pc);
    await _wait(200);
    expect(reads, 1);
    pc.push({'ev': 'agent_session', 'pane': 'chat:b'});
    await _wait(800);
    first.complete(_overview([_chat('a', 'idle')], '1'));
    await _wait(900);
    expect(c.read(agentsOverviewProvider(_mac))!.agents.keys, [
      'chat:a',
      'chat:b',
    ]);
  });

  test('a change pushed to a quiet list is read at once; a burst is read once more', () async {
    var reads = 0;
    final pc = ScriptedComputer({
      'info': (_) => _info(['one_agent']),
      'agents_overview': (_) => _overview([_chat('a', 'idle')], '${++reads}'),
    });
    _phone(pc);
    await _wait(400);
    final before = reads;
    pc.push({'ev': 'agent_session', 'pane': 'chat:a'});
    await _wait(60);
    expect(reads, before + 1);
    for (var i = 0; i < 20; i++) {
      pc.push({'ev': 'agent_session', 'pane': 'chat:a'});
    }
    await _wait(400);
    expect(reads, before + 2);
  });

  test('a failed overview read is said and tried again soon', () async {
    var reads = 0;
    final pc = ScriptedComputer({
      'info': (_) => _info(['one_agent']),
      'agents_overview': (_) => ++reads == 1
          ? const Answer.refused('busy')
          : _overview([_chat('a', 'idle')], '1'),
    });
    final c = _phone(pc);
    await _wait(200);
    expect(c.read(computerAgentsProvider(_mac)).failed, isTrue);
    await _wait(2500);
    final mine = c.read(computerAgentsProvider(_mac));
    expect(mine.rows.map((r) => r.pane), ['chat:a']);
    expect(mine.failed, isFalse);
  });

  test('capabilities that arrive late are read by whoever had asked', () async {
    final info = Completer<Answer>();
    final pc = ScriptedComputer({
      'info': (_) => info.future,
      'agents_overview': (_) => _overview([_chat('a', 'idle')], '1'),
    });
    final c = _phone(pc);
    // Past the connect check's wait: the link is up with no capabilities.
    await _wait(2300);
    expect(c.read(computerAgentsProvider(_mac)).rows, isEmpty);
    info.complete(_info(['one_agent']));
    await _wait(300);
    expect(c.read(computerAgentsProvider(_mac)).rows.map((r) => r.pane), [
      'chat:a',
    ]);
  });

  Future<ScriptedComputer> screen(
    WidgetTester t,
    Map<String, Script> scripts,
  ) async {
    final pc = ScriptedComputer({
      'crewmate_list': (_) => const Answer({'crewmates': <Object>[]}),
      'project_list': (_) => const Answer({'projects': <Object>[]}),
      'agent_status_all': (_) => _panes({}),
      ...scripts,
    });
    await t.pumpWidget(
      demoWrap(const AgentsScreen(), [_mac], transport: () => pc),
    );
    await settle(t);
    return pc;
  }

  Future<void> close(WidgetTester t) async {
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 30));
  }

  testWidgets(
    'a computer whose Atlas has no chats yet is not said to be empty',
    (t) async {
      await screen(t, {'info': (_) => _info([])});
      expect(find.textContaining('No agents'), findsNothing);
      expect(find.textContaining('Update Atlas on Mac'), findsOneWidget);
      await close(t);
    },
  );

  testWidgets('a read that failed is said, with a way to try again', (t) async {
    var up = false;
    await screen(t, {
      'info': (_) => _info(['one_agent']),
      'agents_overview': (_) => up
          ? _overview([_chat('a', 'idle')], '1')
          : const Answer.refused('busy'),
    });
    expect(find.textContaining('No agents'), findsNothing);
    expect(find.textContaining("Couldn't refresh"), findsOneWidget);
    up = true;
    await t.tap(find.text('Try again'));
    await settle(t);
    expect(find.textContaining("Couldn't refresh"), findsNothing);
    expect(find.text('a'), findsOneWidget);
    await close(t);
  });
}
