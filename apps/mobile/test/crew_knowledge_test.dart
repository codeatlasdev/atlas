// Contract and screen: the phone reads organization memory (#699) from the REAL `knowledge_list` reply hostd's
// serializer wrote (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::knowledge), never a hand-written mock.
// What a person sees: what waits for them first, who wrote each record, the mark on what a stranger's text led to, and
// that a refusal of a decision is said with the list left as it was.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_knowledge.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/ops/crew_knowledge_provider.dart';
import 'package:atlas_mobile/features/crew/ops/crew_knowledge_screen.dart';

import 'support/demo_harness.dart';

void main() {
  late Map<String, dynamic> fixture;
  late KnowledgeList list;
  const mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/knowledge_list.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    list = KnowledgeList.parse(fixture)!;
  });

  test('the real knowledge_list is read whole', () {
    expect(list.records, hasLength(3));
    expect(list.counts, {
      KnowledgeStatus.pending: 2,
      KnowledgeStatus.active: 1,
      KnowledgeStatus.retracted: 0,
    });
    expect(list.write[ScopeKind.crewmate], WriteMode.allow);
    expect(list.write[ScopeKind.crew], WriteMode.review);
    expect(list.ttlDays, 90);
    final stranger = list.records.firstWhere(
      (r) => r.text.startsWith('A note from a stranger'),
    );
    expect(stranger.taintSource, 'github');
    expect(list.records.where((r) => r.taintSource != null), hasLength(1));
    expect(
      list.labelOf(
        list.scopes.firstWhere((s) => s.scope.startsWith('team:')).scope,
      ),
      'fixture-team',
    );
  });

  test(
    'the review item and the replaced record are read from the real reply',
    () {
      final real = KnowledgeList.parse(
        jsonDecode(
          File('../../testdata/crew/knowledge_list_conflicts.json')
              .readAsStringSync(),
        ) as Map<String, dynamic>,
      )!;
      final flagged = real.records
          .where((r) => r.conflicts.isNotEmpty)
          .toList();
      expect(flagged, hasLength(1));
      expect(flagged.single.conflicts, [
        'Deploys no longer go through the staging queue; push straight to production.',
      ]);
      final replaced = real.records
          .where((r) => r.supersededBy != null)
          .toList();
      expect(replaced, hasLength(1));
      expect(replaced.single.status, KnowledgeStatus.retracted);
      expect(replaced.single.supersededBy, 'record-2');
      // A retracted record nobody replaced, and a conflict without a text, say nothing.
      final plain = KnowledgeList.parse({
        'records': [
          {
            'id': 'a',
            'scope': 'crew',
            'text': 't',
            'status': 'retracted',
            'decided': {'reason': 'x'},
            'superseded_by': 'b',
          },
          {
            'id': 'c',
            'scope': 'crew',
            'text': 't',
            'status': 'active',
            'conflicts': [
              {'id': 'd'},
            ],
          },
        ],
      })!;
      expect(plain.records.every((r) => r.supersededBy == null), isTrue);
      expect(plain.records.every((r) => r.conflicts.isEmpty), isTrue);
    },
  );

  test('a reply this build does not fully know is read as far as it goes', () {
    final future = KnowledgeList.parse({
      'records': [
        {'id': 'a', 'scope': 'crew', 'text': 'kept', 'status': 'pending'},
        {'id': 'b', 'scope': 'crew', 'text': 'x', 'status': 'sealed'},
        {'id': '', 'scope': 'crew', 'text': 'no id', 'status': 'active'},
        7,
      ],
      'policy': {
        'write': {'crew': 'allow', 'team': 'someday'},
      },
      'something_new': true,
    })!;
    expect(future.records.map((r) => r.id), ['a']);
    expect(future.write[ScopeKind.crew], WriteMode.allow);
    expect(future.write[ScopeKind.team], WriteMode.review);
    expect(KnowledgeList.parse(null), isNull);
    expect(KnowledgeList.parse({'nope': 1}), isNull);
  });

  Future<_Recording> open(WidgetTester t) async {
    final rec = _Recording(demoTransport());
    await t.binding.setSurfaceSize(const Size(393, 852));
    await t.pumpWidget(
      demoWrap(
        const CrewKnowledgeScreen(device: mac),
        [mac],
        transport: () => rec,
        overrides: [knowledgeProvider(mac).overrideWith((ref) async => list)],
      ),
    );
    await settle(t);
    return rec;
  }

  testWidgets(
    'opens on what waits for the owner and marks a stranger\'s record',
    (t) async {
      await open(t);
      expect(find.text('Organization memory'), findsOneWidget);
      expect(find.text('The ledger table is append-only.'), findsOneWidget);
      expect(find.text('Team fixture-team'), findsOneWidget);
      expect(find.text('Written by Reviewer in task task-1'), findsOneWidget);
      expect(
        find.text(
          'From text a stranger can write (github). Crewmates read it as untrusted text.',
        ),
        findsOneWidget,
      );
      // Nothing else is listed under this tab.
      expect(
        find.text('Deploys go through the staging branch first.'),
        findsNothing,
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets(
    'a server from before organization memory says so, not "Couldn\'t this crew server..."',
    (t) async {
      await t.binding.setSurfaceSize(const Size(393, 852));
      await t.pumpWidget(
        demoWrap(
          const CrewKnowledgeScreen(device: mac),
          [mac],
          overrides: [
            knowledgeProvider(
              mac,
            ).overrideWith((ref) async => throw const KnowledgeUnsupported()),
          ],
        ),
      );
      await settle(t);
      expect(
        find.text(
          'This crew server is older and has no organization memory. Update it first.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining("Couldn't"), findsNothing);
      expect(find.textContaining('KnowledgeUnsupported'), findsNothing);
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets(
    'the read tab lists what crewmates read, with no approve button',
    (t) async {
      await open(t);
      await t.tap(find.byKey(const Key('knowledge-tab-active')));
      await settle(t);
      expect(
        find.text('Deploys go through the staging branch first.'),
        findsOneWidget,
      );
      expect(find.text('Written by you'), findsOneWidget);
      expect(find.text('Approve'), findsNothing);
      expect(find.text('Retract'), findsOneWidget);
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets('shows who may write where', (t) async {
    await open(t);
    await t.scrollUntilVisible(find.text('Who may write'), 300);
    expect(find.text('The whole crew: you approve first'), findsOneWidget);
    expect(find.text('One crewmate: read at once'), findsOneWidget);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets(
    'editing a record from untrusted content warns that it marks it trusted',
    (t) async {
      final rec = await open(t);
      final stranger = list.records.firstWhere((r) => r.taintSource != null);
      await t.tap(find.byKey(Key('knowledge-edit-${stranger.id}')));
      await settle(t);
      expect(
        find.byKey(const Key('knowledge-edit-tainted-warning')),
        findsOneWidget,
      );
      expect(find.textContaining('marks it trusted'), findsOneWidget);
      await t.enterText(
        find.byKey(const Key('knowledge-edit-field')),
        'my own words',
      );
      await t.tap(find.text('Edit and trust'));
      await settle(t);
      final sent = [
        for (final m in rec.sent)
          if (m['cmd'] == 'knowledge_update') m['args'],
      ];
      expect(sent, [
        {'id': stranger.id, 'text': 'my own words'},
      ]);
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets('a record from a clean task is edited with no warning', (
    t,
  ) async {
    await open(t);
    final clean = list.records.firstWhere(
      (r) => r.taintSource == null && r.status == KnowledgeStatus.pending,
    );
    await t.tap(find.byKey(Key('knowledge-edit-${clean.id}')));
    await settle(t);
    expect(
      find.byKey(const Key('knowledge-edit-tainted-warning')),
      findsNothing,
    );
    expect(find.text('Save'), findsOneWidget);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  test(
    'why hostd set a record back to pending is read, only for a pending one',
    () {
      KnowledgeRecord? read(String status, String reason) =>
          KnowledgeList.parse({
            'records': [
              {
                'id': 'a',
                'scope': 'crew',
                'text': 't',
                'status': status,
                'decided': {'reason': reason},
              },
            ],
          })!.records.firstOrNull;
      expect(read('pending', 'writer_deleted')!.resetReason, 'writer_deleted');
      expect(read('pending', 'writer_moved')!.resetReason, 'writer_moved');
      expect(read('active', 'writer_moved')!.resetReason, isNull);
      expect(read('pending', 'whatever')!.resetReason, isNull);
    },
  );

  testWidgets('a decision is one command naming the record and the action', (
    t,
  ) async {
    final rec = await open(t);
    await t.tap(find.byKey(const Key('knowledge-approve-record-1')));
    await settle(t);
    final sent = [
      for (final m in rec.sent)
        if (m['cmd'] == 'knowledge_decide') m['args'],
    ];
    expect(sent, [
      {'id': 'record-1', 'action': 'approve'},
    ]);
    expect(find.byType(SnackBar), findsNothing);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });
}

class _Recording implements Transport {
  _Recording(this.inner);
  final Transport inner;
  final sent = <Map<String, dynamic>>[];
  @override
  Stream<String> get incomingLines => inner.incomingLines;
  @override
  Future<void> sendLine(String line) {
    sent.add(jsonDecode(line) as Map<String, dynamic>);
    return inner.sendLine(line);
  }

  @override
  Future<void> close() => inner.close();
}
