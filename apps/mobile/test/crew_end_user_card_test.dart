// #1394: a `choose` or `input` card of a task an end user of an app started is a question TO that end user. The phone shows it
// read-only to the team ("Waiting for Eduardo (via Koatla)"), lists it in Needs you the same way, and words hostd's refusal of a
// member's answer itself. The task, the attention entry and the refusal are what the real hostd wrote
// (`testdata/crew/crewmate_task_end_user_card.json`, `crew_attention_end_user.json`, and `hostd-reply-errors.json` of the
// desktop), from crates/atlas-host's `a_card_for_an_end_user_is_read_only_for_members_and_refused_when_a_member_answers`.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart' show OutlinedButton;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/features/crew/run/attention_screen.dart';
import 'package:atlas_mobile/features/crew/run/attention_text.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

dynamic _json(String path) => jsonDecode(File(path).readAsStringSync());
dynamic _crew(String name) => _json('../../testdata/crew/$name');

/// A computer that records what the phone sends and answers `{}`.
class _Recording implements Transport {
  final sent = <Map<String, dynamic>>[];
  final _in = StreamController<String>.broadcast();
  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    sent.add(m);
    scheduleMicrotask(
      () => _in.add(
        jsonEncode({
          'id': m['id'],
          'ok': true,
          'data': m['cmd'] == 'info' ? {'proto': kAppProto} : {},
        }),
      ),
    );
  }
}

void main() {
  final en = lookupAppLocalizations(const Locale('en'));
  final pt = lookupAppLocalizations(const Locale('pt', 'BR'));

  testWidgets(
    'the card of an end user is read, not answered: no option to tap, whom it waits for, and Cancel task',
    (t) async {
      final task = CrewmateTask.fromJson(
        (_crew('crewmate_task_end_user_card.json') as Map).cast(),
      );
      expect(task.forEndUser?.name, 'Eduardo');
      final computer = _Recording();
      await t.binding.setSurfaceSize(const Size(393, 852));
      await t.pumpWidget(
        demoWrap(
          Consumer(
            builder: (_, ref, _) {
              ref.watch(connectionNotifierProvider(_mac));
              return TaskActionCard(task: task, device: _mac, crewmateId: 'c1');
            },
          ),
          const [_mac],
          transport: () => computer,
        ),
      );
      await settle(t);
      expect(find.text(task.action!.question!), findsOneWidget);
      for (final o in task.action!.options) {
        expect(find.text(o), findsOneWidget);
      }
      expect(find.text('Waiting for Eduardo (via Koatla)'), findsOneWidget);
      // The only button is the one that ends the task: no option is one.
      expect(find.byType(OutlinedButton), findsOneWidget);
      expect(find.text('Cancel task'), findsOneWidget);
      // What the team can still do is end the task.
      await t.tap(find.text('Cancel task'));
      await settle(t);
      expect(
        computer.sent.map((m) => m['cmd']),
        isNot(contains('crewmate_action_answer')),
      );
      expect(computer.sent.map((m) => m['cmd']), contains('crewmate_cancel'));
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  // At the largest text size the age used to take the whole row and the crewmate's name collapsed to nothing, so the row
  // said whom it waits for but not on which crewmate.
  testWidgets(
    'a Needs you row keeps the crewmate\'s name at the largest text size',
    (t) async {
      final e = parseAttention(_crew('crew_attention_end_user.json'))!.single;
      await t.binding.setSurfaceSize(const Size(393, 852));
      addTearDown(() => t.binding.setSurfaceSize(null));
      t.platformDispatcher.textScaleFactorTestValue = 3.0;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      await t.pumpWidget(
        demoWrap(
          SingleChildScrollView(
            child: AttentionTile(
              item: (device: _mac, entry: e, readAt: DateTime.now()),
              onTap: () {},
            ),
          ),
          const [_mac],
        ),
      );
      await settle(t);
      expect(find.text(e.crewmateName), findsOneWidget);
      // The name and the age share a line only when both fit it; the name is never cut to make room.
      expect(t.getSize(find.text(e.crewmateName)).width, greaterThan(25));
      expect(t.takeException(), isNull);
    },
  );

  test('Needs you says whom the card waits for instead of what to answer', () {
    final entries = parseAttention(_crew('crew_attention_end_user.json'))!;
    final e = entries.single;
    expect(e.forEndUser?.name, 'Eduardo');
    expect(answerMeaning(en, e), 'Waiting for Eduardo (via Koatla)');
    expect(answerMeaning(pt, e), 'Aguardando Eduardo (via Koatla)');
  });

  test(
    'a member who answers it is told whose it is, in the phone language',
    () {
      final errors =
          (_json('../../testdata/hostd/hostd-reply-errors.json')['errors']
              as List);
      final wire = (errors.firstWhere(
        (e) => e['code'] == cardEndUserOnly,
      ) as Map).cast<String, dynamic>();
      final refusal = HostRefusal.fromReply({
        'ok': false,
        'error': wire['message'],
        'code': wire['code'],
        'args': wire['args'],
      });
      expect(
        said(en, cardFailure(en, refusal)),
        'This card is a question to Eduardo (via Koatla): only they can answer it',
      );
      expect(
        said(pt, cardFailure(pt, refusal)),
        'Este card é uma pergunta para Eduardo (via Koatla): só essa pessoa pode respondê-lo',
      );
    },
  );
}

String said(AppLocalizations l, Object error) =>
    Problem.brief(l, error).message;
