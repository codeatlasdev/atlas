import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/crew/digest/digests_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_audit_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_knowledge_screen.dart';
import 'package:atlas_mobile/features/crew/ops/crew_settings_screen.dart';
import 'package:atlas_mobile/features/crew/people/crew_people_screen.dart';
import 'package:atlas_mobile/features/git/changes_screen.dart';
import 'package:atlas_mobile/features/projects/logs_page.dart';

import 'support/demo_harness.dart';

// Regression (L4-035): every secondary screen sat on a spinner in the middle of an empty page while it loaded;
// over the relay that is seconds. They draw the shape of what is coming instead.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

const _project = ProjectInfo(
  id: 'p1',
  root: '/p1',
  name: 'shop',
  running: false,
  services: [],
  agents: [],
);

/// A computer that connects, says it can do everything, and then never answers anything else.
class _Silent implements Transport {
  final _inner = demoTransport();

  @override
  Stream<String> get incomingLines => _inner.incomingLines.map((l) {
    final j = jsonDecode(l) as Map<String, dynamic>;
    final data = j['data'];
    if (data is Map && data['caps'] is List) {
      data['caps'] = [
        ...data['caps'] as List,
        for (final c in ['knowledge', 'people', 'value', 'invites']) 'crew_$c',
      ];
    }
    return jsonEncode(j);
  });

  @override
  Future<void> sendLine(String line) async {
    if ((jsonDecode(line) as Map)['cmd'] == 'info') await _inner.sendLine(line);
  }

  @override
  Future<void> close() => _inner.close();
}

class _Connected extends ConsumerWidget {
  const _Connected(this.child);
  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) =>
      ref.watch(connectionNotifierProvider(_mac)).value == null
      ? const SizedBox()
      : child;
}

const _screens = <String, Widget>{
  'digests': DigestsScreen(device: _mac),
  'audit': CrewAuditScreen(device: _mac, title: 'demo'),
  'memory': CrewKnowledgeScreen(device: _mac),
  'crew settings': CrewSettingsScreen(device: _mac),
  'people': CrewPeopleScreen(device: _mac, serverName: 'demo'),
  'changes': ChangesScreen(device: _mac, project: _project),
  'logs': LogsPage(device: _mac, projectId: 'p1', services: ['api']),
};

void main() {
  for (final MapEntry(key: name, value: screen) in _screens.entries) {
    testWidgets('$name loads as a skeleton, never a spinner', (t) async {
      await t.pumpWidget(
        demoWrap(_Connected(screen), [_mac], transport: _Silent.new),
      );
      for (var i = 0; i < 5; i++) {
        await t.pump(const Duration(milliseconds: 100));
      }
      expect(find.byType(CircularProgressIndicator), findsNothing);
      expect(find.byType(Skeleton), findsOneWidget);
      await t.pumpWidget(const SizedBox());
      await t.pump(const Duration(seconds: 60));
    });
  }
}
