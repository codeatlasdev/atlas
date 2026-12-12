import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart' show startGateCap;
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/start_gate.rs, UPDATE_FIXTURES=1):
// a crewmate's automations as `crewmate_list` sends them, with the limits each one can carry.
List<Map<String, dynamic>> _fixture() =>
    ((jsonDecode(
              File('../../testdata/crew/trigger_limits.json')
                  .readAsStringSync(),
            ) as Map)['triggers']
            as List)
        .cast<Map<String, dynamic>>();

// Incident guarded: `crewmate_triggers_set` replaces the whole automation, so a build that parsed an automation
// without its limits took every one off the first time the owner edited anything on the phone.
void main() {
  test('every limit survives parse and save', () {
    for (final j in _fixture()) {
      final out = Trigger.fromJson(j).toJson();
      for (final key in ['cooldown_s', 'max_per_hour', 'missed']) {
        expect(out[key], j[key], reason: '${j['id']} $key');
      }
      expect(out['quiet_ok'], j['quiet_ok'] ?? false, reason: '${j['id']}');
    }
  });

  test('an automation with no limits says so, with nulls', () {
    // hostd keeps the stored limits of an automation that mentions none of the four fields (a phone from before them
    // drops what it does not know), so a limit that is not set is sent as null: that is how one is cleared.
    final plain = Trigger.fromJson(
      _fixture().firstWhere((j) => j['id'] == 'plain'),
    );
    final out = plain.toJson();
    for (final key in ['cooldown_s', 'max_per_hour', 'missed']) {
      expect(out.containsKey(key), isTrue, reason: key);
      expect(out[key], isNull, reason: key);
    }
    expect(out['quiet_ok'], false);
  });

  test('the server without start_gate is told by its cap', () {
    expect(
      HostInfo(version: 'v', caps: ['crew', startGateCap]).hasStartGate,
      isTrue,
    );
    expect(HostInfo(version: 'v', caps: ['crew']).hasStartGate, isFalse);
  });

  test('the editor hands every limit back untouched', () {
    for (final j in _fixture()) {
      final t = Trigger.fromJson(j);
      final draft = AutomationDraft(t);
      addTearDown(draft.dispose);
      expect(draft.valid, isTrue);
      expect(
        draft.toTrigger().limits.toJson(),
        t.limits.toJson(),
        reason: '${j['id']}',
      );
    }
  });

  test('a cooldown that is not whole minutes is not rounded unless edited', () {
    final t = Trigger.fromJson({
      'id': 'x',
      'kind': {'type': 'interval', 'every_secs': 300},
      'enabled': true,
      'prompt': 'p',
      'cooldown_s': 90,
    });
    final draft = AutomationDraft(t);
    addTearDown(draft.dispose);
    expect(draft.buildLimits().cooldownS, 90);
    draft.cooldownMinutes.text = '5';
    expect(draft.buildLimits().cooldownS, 300);
    draft.cooldownMinutes.clear();
    expect(draft.buildLimits().cooldownS, isNull);
  });

  test('a limit that is not a whole number of at least 1 cannot be saved', () {
    final draft = AutomationDraft(null);
    addTearDown(draft.dispose);
    draft.prompt.text = 'do it';
    expect(draft.valid, isTrue);
    for (final bad in ['0', '-2', '1.5', 'abc']) {
      draft.maxPerHour.text = bad;
      expect(draft.valid, isFalse, reason: bad);
    }
    draft.maxPerHour.text = '4';
    expect(draft.valid, isTrue);
  });

  test('the missed-run policy goes only with a schedule or an interval', () {
    final draft = AutomationDraft(null);
    addTearDown(draft.dispose);
    draft.missed = MissedPolicy.skip;
    draft.kind = AutomationKind.schedule;
    expect(draft.buildLimits().missed, MissedPolicy.skip);
    draft.kind = AutomationKind.github;
    expect(draft.buildLimits().missed, MissedPolicy.runOnce);
  });

  test('a policy this build does not know reads as the default', () {
    expect(MissedPolicy.of('later'), MissedPolicy.runOnce);
    expect(MissedPolicy.of(null), MissedPolicy.runOnce);
  });
}
