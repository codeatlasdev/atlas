import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';

import 'support/demo_harness.dart';

// The phone screens of plan usage (#1267), on the demo computer: only what the plan adds is answered here.
const _mac = MacDevice(nodeId: 'demo', name: 'Demo MacBook');

/// The demo computer whose crew settings have the hold rule; it keeps what the phone saves.
class _WithHoldRule implements Transport {
  final _demo = demoTransport();
  final _mine = StreamController<String>.broadcast();
  final saved = <Map<String, dynamic>>[];
  late final _sub = _demo.incomingLines.listen(_mine.add);

  @override
  Stream<String> get incomingLines {
    _sub;
    return _mine.stream;
  }

  @override
  Future<void> close() async {
    await _sub.cancel();
    await _demo.close();
    await _mine.close();
  }

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final data = switch (m['cmd']) {
      'crew_settings_get' => {'short_replies': true, 'plan_hold_pct': null},
      'crew_settings_set' => <String, Object?>{},
      _ => null,
    };
    if (data == null) return _demo.sendLine(line);
    if (m['cmd'] == 'crew_settings_set') {
      saved.add((m['args'] as Map).cast<String, dynamic>());
    }
    scheduleMicrotask(
      () => _mine.add(jsonEncode({'id': m['id'], 'ok': true, 'data': data})),
    );
  }
}

void main() {
  testWidgets('the crew list warns on the crewmate whose plan is nearly used', (
    t,
  ) async {
    await t.binding.setSurfaceSize(const Size(393, 852));
    final readings = parsePlanUsage({
      'readings': [
        {
          'engine': 'claude',
          'account': 'default',
          'state': 'ok',
          'crewmates': ['crewmate-2'],
          'windows': [
            {'name': 'week', 'used_pct': 92},
          ],
        },
      ],
    });
    await t.pumpWidget(
      demoWrap(
        const CrewScreen(),
        [_mac],
        overrides: [
          planUsageProvider(_mac).overrideWith((ref) async => readings),
        ],
      ),
    );
    await settle(t);
    expect(find.byKey(const Key('plan-dot-crewmate-2')), findsOneWidget);
    expect(
      find.byWidgetPredicate((w) => w.key.toString().contains('plan-dot-')),
      findsOneWidget,
    );
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });

  testWidgets('crew settings saves the hold rule', (t) async {
    await t.binding.setSurfaceSize(const Size(393, 852));
    final server = _WithHoldRule();
    await t.pumpWidget(
      demoWrap(const CrewSettingsScreen(device: _mac), [
        _mac,
      ], transport: () => server),
    );
    await settle(t);
    final option = find.text('Above 80%');
    await t.scrollUntilVisible(
      option,
      300,
      scrollable: find.byType(Scrollable).first,
    );
    await t.ensureVisible(option);
    await settle(t);
    await t.tap(option);
    await settle(t);
    expect(server.saved.single['plan_hold_pct'], 80);
    await t.pumpWidget(const SizedBox());
    await settle(t);
  });
}
