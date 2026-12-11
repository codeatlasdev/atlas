// Contract: the Crew tab's organization page reads teams, charters and reports_to from the REAL Rust replies.
// The fixture is written by the Rust serializer, never by hand:
// UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests
// #698 acceptance (Scenario H): the owner sees organization, teams, agents and current work in one view; a server
// before teams keeps listing every crewmate; nothing is hidden because it does not resolve.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/org/org_calls.dart';
import 'package:atlas_mobile/features/crew/org/org_outline.dart';

void main() {
  late Map<String, dynamic> fixture;
  const device = MacDevice(nodeId: 'one', name: 'box one');

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/crew_org.json').readAsStringSync(),
    ) as Map<String, dynamic>;
  });

  List<CrewEntry> entries() => [
    for (final c in (fixture['crewmate_list'] as Map)['crewmates'] as List)
      (
        crewmate: CrewmateEntry.fromJson((c as Map).cast<String, dynamic>()),
        device: device,
        hostName: 'box one',
        online: true,
      ),
  ];
  List<({MacDevice device, String hostName, List<CrewGroup> groups})>
  servers() => [
    (
      device: device,
      hostName: 'box one',
      groups: parseCrewGroups(fixture['group_list']),
    ),
  ];

  CrewEntry by(List<CrewEntry> es, String name) =>
      es.firstWhere((e) => e.crewmate.name == name);

  test('the real group_list carries the mission and the teams', () {
    final g = parseCrewGroups(fixture['group_list']).single;
    expect(g.mission, 'Keep Atlas shipping.');
    final t = g.teams.single;
    expect(t.name, 'Builders');
    expect(t.members.toSet(), {'crewmate-aria', 'crewmate-bo'});
    expect((t.policyRules, t.policyBudget, t.policyError), (1, true, null));
  });

  test('the real crewmate_list carries where each crewmate sits', () {
    final es = entries();
    final aria = by(es, 'Aria').crewmate.org!;
    expect(aria.team, 'team-builders');
    expect(aria.reportsTo, 'crewmate-boss');
    expect(aria.charter!.mission, 'Own the phone app.');
    expect(aria.charter!.owns, ['apps/mobile/**']);
    expect(aria.charter!.escalation, 'Ask the boss first.');
    expect(by(es, 'Boss').crewmate.org!.charter!.mission, 'Lead the crew.');
    expect(by(es, 'Lone').crewmate.org, isNull);
  });

  test('a malformed org or team is dropped, never thrown on', () {
    expect(
      CrewmateOrg.tryParse({'team': 3, 'reports_to': '', 'charter': 'x'}),
      isNull,
    );
    expect(CrewmateOrg.tryParse(null), isNull);
    expect(
      parseCrewTeams([
        {'name': 'x'},
        {'id': 't'},
        null,
        3,
      ]),
      isEmpty,
    );
    expect(
      parseCrewGroups({
        'groups': [
          {'id': 'g', 'name': 'Old'},
        ],
      }).single.teams,
      isEmpty,
    );
  });

  test('the capability gates the screens', () {
    expect(
      HostInfo.fromJson({
        'caps': ['crew', crewOrgCap],
      }).hasOrg,
      isTrue,
    );
    expect(
      HostInfo.fromJson({
        'caps': ['crew'],
      }).hasOrg,
      isFalse,
    );
  });

  group('the outline', () {
    test('one lane per group then the default group, teams then no team, indented by who reports to whom', () {
      final lanes = buildOrgLanes(entries(), servers());
      expect(lanes.map((l) => l.group?.name), ['Atlas', null]);
      final atlas = lanes.first.columns;
      expect(atlas.map((c) => c.team?.name), ['Builders', null]);
      expect(
        atlas.first.rows.map(
          (r) => (r.entry.crewmate.name, r.indent, r.reportsTo),
        ),
        [('Aria', 0, 'Boss'), ('Bo', 1, null)],
      );
      expect(atlas.last.rows.map((r) => r.entry.crewmate.name), ['Boss']);
      expect(lanes.last.columns.single.rows.single.entry.crewmate.name, 'Lone');
    });

    test('every crewmate is listed exactly once', () {
      final lanes = buildOrgLanes(entries(), servers());
      final ids = [
        for (final l in lanes)
          for (final c in l.columns)
            for (final r in c.rows) r.entry.crewmate.id,
      ];
      expect(ids.toSet(), entries().map((e) => e.crewmate.id).toSet());
      expect(ids.length, ids.toSet().length);
    });

    test('a server with no groups is one lane with everyone, as the list always showed', () {
      final lanes = buildOrgLanes(entries(), [
        (device: device, hostName: 'box one', groups: const <CrewGroup>[]),
      ]);
      expect(lanes, hasLength(1));
      expect(lanes.single.group, isNull);
      expect(lanes.single.columns.single.rows, hasLength(4));
    });

    test(
      'a manager outside the group is said, and a cycle still lists both',
      () {
        final es = entries();
        final bo = by(es, 'Bo');
        final lonely = [bo];
        final lanes = buildOrgLanes(lonely, servers());
        final row = lanes.first.columns.first.rows.single;
        expect(
          (row.indent, row.managerOutside, row.reportsTo),
          (0, true, null),
        );

        CrewEntry withBoss(CrewEntry e, String boss) => (
          crewmate: CrewmateEntry.fromJson({
            'id': e.crewmate.id,
            'name': e.crewmate.name,
            'group': e.crewmate.group,
            'org': {'team': 'team-builders', 'reports_to': boss},
          }),
          device: e.device,
          hostName: e.hostName,
          online: true,
        );
        final loop = [
          withBoss(by(es, 'Aria'), 'crewmate-bo'),
          withBoss(bo, 'crewmate-aria'),
        ];
        final rows = buildOrgLanes(loop, servers()).first.columns.first.rows;
        expect(rows.map((r) => r.entry.crewmate.name).toSet(), {'Aria', 'Bo'});
        expect(rows, hasLength(2));
      },
    );

    test(
      'a delegation that is not over shows under the one that handed it over',
      () {
        final es = entries();
        Map<String, dynamic> task(String state, String from) => {
          'id': 't-$state',
          'ts': 1,
          'source': 'delegation',
          'prompt': 'Review the PR',
          'state': state,
          'run': {
            'parent': {'crewmate': from, 'task': 'p'},
            'depth': 1,
          },
        };
        CrewmateTask t(String state, String from) =>
            CrewmateTask.fromJson(task(state, from));
        final lanes = buildOrgLanes(
          es,
          servers(),
          tasks: {
            'one/crewmate-bo': [
              t('running', 'crewmate-aria'),
              t('done', 'crewmate-aria'),
            ],
          },
        );
        final aria = lanes.first.columns.first.rows.firstWhere(
          (r) => r.entry.crewmate.name == 'Aria',
        );
        expect(aria.handing.map((h) => (h.name, h.what)), [
          ('Bo', 'Review the PR'),
        ]);
        expect(
          lanes.first.columns.first.rows.where((r) => r.handing.isNotEmpty),
          hasLength(1),
        );
      },
    );
  });

  test(
    'a typed charter: one path per line, blanks dropped, an empty one is empty',
    () {
      final c = charterOf(' Own it ', 'apps/**\n\n docs/** \n', '');
      expect(c.mission, 'Own it');
      expect(c.owns, ['apps/**', 'docs/**']);
      expect(c.escalation, isNull);
      expect(charterOf('  ', '\n', ' ').isEmpty, isTrue);
    },
  );
}
