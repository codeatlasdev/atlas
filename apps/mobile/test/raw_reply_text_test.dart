import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/git/changes_screen.dart';
import 'package:atlas_mobile/features/projects/logs_page.dart';
import 'package:atlas_mobile/features/projects/project_detail_screen.dart';

import 'support/demo_harness.dart';

// Regression (1.0.2): a request the computer did not accept was shown as it came: "forbidden: read", or the word
// "error" when the reply said nothing. It has to be a sentence, with the raw text at most under "Details".

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

const _project = ProjectInfo(
  id: 'p1',
  root: '/p1',
  name: 'shop',
  running: false,
  services: [],
  agents: [],
);

/// The demo computer, except that [refused] commands answer `ok: false` with [error] (none when null).
class _Refusing implements Transport {
  _Refusing(this.refused, this.error);
  final Set<String> refused;
  final String? error;
  final _inner = demoTransport();
  final _out = StreamController<String>.broadcast();
  late final _sub = _inner.incomingLines.listen(_out.add);

  @override
  Stream<String> get incomingLines {
    _sub;
    return _out.stream;
  }

  @override
  Future<void> sendLine(String line) async {
    final j = jsonDecode(line) as Map<String, dynamic>;
    if (!refused.contains(j['cmd'])) return _inner.sendLine(line);
    scheduleMicrotask(
      () => _out.add(jsonEncode({'id': j['id'], 'ok': false, 'error': ?error})),
    );
  }

  @override
  Future<void> close() async {
    await _inner.close();
    await _out.close();
  }
}

final _screens = <String, (String, Widget)>{
  'project': (
    'project_detail',
    const ProjectDetailScreen(device: _mac, project: _project),
  ),
  'changes': (
    'git_status',
    const ChangesScreen(device: _mac, project: _project),
  ),
  'logs': (
    'project_logs',
    const LogsPage(device: _mac, projectId: 'p1', services: ['api']),
  ),
};

Iterable<String> _shown(WidgetTester t) => t
    .widgetList<RichText>(find.byType(RichText))
    .map((w) => w.text.toPlainText());

/// [child] once the computer is connected, as when a screen is opened from the project.
class _Connected extends ConsumerWidget {
  const _Connected(this.child);
  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) =>
      ref.watch(connectionNotifierProvider(_mac)).value == null
      ? const SizedBox()
      : child;
}

void main() {
  for (final MapEntry(key: name, value: (cmd, screen)) in _screens.entries) {
    for (final error in <String?>['forbidden: read', null]) {
      testWidgets('$name says why in words (reply error: $error)', (t) async {
        await t.pumpWidget(
          demoWrap(_Connected(screen), [
            _mac,
          ], transport: () => _Refusing({cmd}, error)),
        );
        await settle(t);
        final shown = _shown(t).toList();
        expect(shown, isNot(contains('error')));
        expect(shown, isNot(contains('forbidden: read')));
        expect(
          shown.join('\n'),
          contains(error == null ? 'The computer refused' : 'does not include'),
        );
        await t.pumpWidget(const SizedBox());
        await t.pump(const Duration(seconds: 30));
      });
    }
  }
}
