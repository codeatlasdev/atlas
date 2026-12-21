// Contract: a crew server newer than this app sends values it has never seen (a task state, a card kind, a trigger
// type, a crewmate state, a GitHub origin kind, a GitHub event). Every list still loads, the item is kept and reads
// as "Update Atlas to see this", and saving the trigger list sends the unknown trigger back unchanged.
// The fixture is written by the Rust serializer with one value of each set replaced, never by hand:
// UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::unknown_values
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/features/crew/automations.dart';
import 'package:atlas_mobile/features/crew/board.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:flutter/widgets.dart' show Locale;

final _l = lookupAppLocalizations(const Locale('en'));

const _neutral = 'Update Atlas to see this';

void main() {
  late Map<String, dynamic> fixture;
  late String unknown;

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/crew_unknown_values.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    unknown = fixture['unknown'] as String;
  });

  List<CrewmateTask> tasks() => [
    for (final t in (fixture['tasks'] as Map)['tasks'] as List)
      CrewmateTask.fromJson((t as Map).cast()),
  ];
  CrewmateTask task(String id) => tasks().firstWhere((t) => t.id == id);
  List<CrewmateEntry> crewmates() =>
      parseCrewList((fixture['list'] as Map).cast(), 'x').crewmates;
  CrewmateEntry crewmate(String id) =>
      crewmates().firstWhere((c) => c.id == id);

  test(
    'the crewmate list loads with an unknown state; the known one is untouched',
    () {
      expect(crewmates().map((c) => c.id), [
        'crewmate-automated',
        'crewmate-newer',
      ]);
      expect(crewmate('crewmate-newer').state, unknown);
      expect(crewmate('crewmate-newer').stateKnown, isFalse);
      expect(crewmate('crewmate-automated').stateKnown, isTrue);
    },
  );

  test(
    'every task loads; only the unknown state and card kind are flagged',
    () {
      expect(tasks().map((t) => t.id), [
        'task-done',
        'task-state',
        'task-card',
        'task-add-trigger',
        'task-origin',
      ]);
      expect(task('task-done').stateKnown, isTrue);
      expect(task('task-state').stateKnown, isFalse);
      expect(task('task-card').action!.known, isFalse);
      expect(task('task-add-trigger').action!.known, isTrue);
    },
  );

  test(
    'a task in an unknown state is on the board under Needs you, not dropped',
    () {
      final newer = crewmate('crewmate-newer');
      final entries = [
        for (final t in tasks())
          BoardEntry(hostKey: '', crewmate: newer, task: t),
      ];
      final cols = boardColumns(
        entries,
        DateTime.utc(2023, 11, 15).millisecondsSinceEpoch,
      );
      final needsYou = cols.firstWhere((c) => c.id == ColumnId.needsYou);
      expect(needsYou.cards.map((c) => c.task.id), contains('task-state'));
    },
  );

  test('a GitHub origin kind it does not know still loads with its fields', () {
    final origin = task('task-origin').origin!;
    expect(origin.kind, unknown);
    expect(origin.repo, 'o/r');
    expect(origin.number, 7);
  });

  group('triggers', () {
    List<Trigger> triggers() => crewmate('crewmate-automated').triggers;

    test('an unknown trigger kind is an UnknownTrigger, not a schedule', () {
      expect(triggers().map((t) => t.kind.runtimeType), [
        ScheduleTrigger,
        UnknownTrigger,
        GithubTrigger,
      ]);
      expect(
        describeTrigger(_l, triggers()[1].kind, unknown: _neutral),
        _neutral,
      );
    });

    test('an unknown trigger inside an add_trigger card is unknown too', () {
      final kind = task('task-add-trigger').action!.triggerKind;
      expect(kind, isA<UnknownTrigger>());
    });

    test(
      'an unknown GitHub event is described as neutral and kept in the list',
      () {
        final gh = triggers()[2].kind as GithubTrigger;
        expect(gh.events, ['mention', unknown]);
        final text = describeTrigger(_l, gh, unknown: _neutral);
        expect(text, contains(_neutral));
        expect(text, contains('you receive a mention'));
        expect(gh.toJson()['events'], ['mention', unknown]);
      },
    );

    // What the profile sends as `crewmate_triggers_set`: every trigger's toJson. An edit of another trigger, a
    // toggle and a delete of another must hand the unknown one back exactly as the server wrote it.
    test('saving the list sends the unknown trigger back byte for byte', () {
      final wire =
          (((fixture['list'] as Map)['crewmates'] as List)
                  .cast<Map>()
                  .firstWhere(
                    (c) => c['id'] == 'crewmate-automated',
                  )['triggers']
              as List)[1];
      final sent = [for (final t in triggers()) t.toJson()];
      expect(sent[1], wire);

      final toggled = [
        for (final t in triggers())
          (t.id == 't-sched' ? t.copyWith(enabled: false) : t).toJson(),
      ];
      expect(toggled[1], wire);

      final disabledUnknown = triggers()[1].copyWith(enabled: false).toJson();
      expect(disabledUnknown['kind'], wire['kind']);
      expect(disabledUnknown['id'], 't-future');
    });
  });
}
