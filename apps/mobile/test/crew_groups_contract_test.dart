// Contract: the Crew tab lists crewmates by group across crew servers from the REAL Rust replies.
// The fixture is written by the Rust serializer, never by hand:
// UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::groups
// #804 acceptance: with two crew servers the logbook is by group, each group naming its server; a server with no
// groups lists as before; a build from before groups keeps showing every crewmate.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

void main() {
  late Map<String, dynamic> fixture;

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/crew_groups.json').readAsStringSync(),
    ) as Map<String, dynamic>;
  });

  CrewEntry entry(MacDevice device, String hostName, String key) => (
    crewmate: CrewmateEntry.fromJson(
      (fixture[key] as Map).cast<String, dynamic>(),
    ),
    device: device,
    hostName: hostName,
    online: true,
  );

  const one = MacDevice(nodeId: 'one', name: 'box one');
  const two = MacDevice(nodeId: 'two', name: 'box two');
  const plain = MacDevice(nodeId: 'plain', name: 'plain box');

  test('the real group_list is read whole', () {
    final groups = parseCrewGroups(fixture['group_list']);
    expect(groups.map((g) => g.name), ['Alpha', 'Beta']);
    expect(groups.first.projects, ['https://github.com/acme/alpha']);
    expect(groups.first.members, ['crewmate-fixture-a', 'crewmate-fixture-b']);
    expect(groups.last.members, isEmpty);
  });

  test('a malformed entry or reply is skipped, never thrown on', () {
    final future = {
      'groups': [
        {
          ...(fixture['group_list'] as Map)['groups'][0] as Map,
          'max_agents': 2,
        },
        {'name': 'no id'},
        null,
        7,
      ],
    };
    expect(parseCrewGroups(future).map((g) => g.id), ['group-fixture-a']);
    for (final bad in [
      null,
      7,
      'x',
      <String, dynamic>{},
      {'groups': 'no'},
    ]) {
      expect(parseCrewGroups(bad), isEmpty);
    }
  });

  test(
    'a crewmate of the real crewmate_list carries its group only in one',
    () {
      expect(
        CrewmateEntry.fromJson(
          (fixture['crewmate_in_group'] as Map).cast<String, dynamic>(),
        ).group,
        'group-fixture-a',
      );
      expect(
        CrewmateEntry.fromJson(
          (fixture['crewmate_in_default_group'] as Map).cast<String, dynamic>(),
        ).group,
        isNull,
      );
    },
  );

  test('group_changed refreshes the crew list like the other crew events', () {
    final event = fixture['group_changed_event'] as Map<String, dynamic>;
    expect(event['ev'], 'group_changed');
    expect(isCrewListPush(event), isTrue);
  });

  test(
    'two crew servers: groups first, each naming its server; the rest stay',
    () {
      final groups = parseCrewGroups(fixture['group_list']);
      final entries = [
        entry(one, 'box one', 'crewmate_in_group'),
        entry(one, 'box one', 'crewmate_in_default_group'),
        entry(two, 'box two', 'crewmate_in_group'),
        entry(plain, 'plain box', 'crewmate_in_default_group'),
      ];
      final split = groupCrewEntries(entries, [
        (device: one, hostName: 'box one', groups: groups),
        (device: two, hostName: 'box two', groups: groups.sublist(0, 1)),
        (device: plain, hostName: 'plain box', groups: const []),
      ]);

      expect(split.groups.map((g) => (g.hostName, g.group.name)), [
        ('box one', 'Alpha'),
        ('box one', 'Beta'),
        ('box two', 'Alpha'),
      ]);
      expect(split.groups[0].entries.map((e) => e.device.nodeId), ['one']);
      expect(split.groups[1].entries, isEmpty);
      expect(split.groups[2].entries.map((e) => e.device.nodeId), ['two']);
      expect(split.rest.map((e) => e.device.nodeId), ['one', 'plain']);
    },
  );

  test('a server with no groups has the whole logbook as before', () {
    final entries = [
      entry(plain, 'plain box', 'crewmate_in_default_group'),
      entry(plain, 'plain box', 'crewmate_in_group'),
    ];
    final split = groupCrewEntries(entries, [
      (device: plain, hostName: 'plain box', groups: const []),
    ]);
    expect(split.groups, isEmpty);
    // A crewmate that names a group its server did not list is never hidden.
    expect(split.rest, entries);
  });
}
