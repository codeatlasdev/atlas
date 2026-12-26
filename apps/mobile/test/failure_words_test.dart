import 'dart:async';
import 'dart:convert';

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/features/crew/run/attention_screen.dart';
import 'package:atlas_mobile/features/git/changes_screen.dart';
import 'package:atlas_mobile/features/projects/logs_page.dart';

import 'support/demo_harness.dart';

// Regression (1.0.2): a failure that came with its own text and no code was shown as that text, in English
// ("fatal: index.lock exists", "Bad state: crew_attention: not a list", "PlatformException(...)"). A translated
// sentence says it first; the original is there under Details, for whoever has to fix it.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
const _sentence = 'That didn\'t work. The reason is under Details.';

const _project = ProjectInfo(
  id: 'p1',
  root: '/p1',
  name: 'shop',
  running: false,
  services: [],
  agents: [],
);

/// The demo computer, except that [cmd] answers with [reply] (merged over its id).
class _Answers implements Transport {
  _Answers(this.cmd, this.reply);
  final String cmd;
  final Map<String, Object?> reply;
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
    if (j['cmd'] != cmd) return _inner.sendLine(line);
    scheduleMicrotask(() => _out.add(jsonEncode({'id': j['id'], ...reply})));
  }

  @override
  Future<void> close() async {
    await _inner.close();
    await _out.close();
  }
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

Future<void> _open(
  WidgetTester t,
  Widget screen,
  String cmd,
  Map<String, Object?> reply,
) async {
  await t.pumpWidget(
    demoWrap(_Connected(screen), [_mac], transport: () => _Answers(cmd, reply)),
  );
  await settle(t);
}

String _shown(WidgetTester t) => t
    .widgetList<RichText>(find.byType(RichText))
    .map((w) => w.text.toPlainText())
    .join('\n');

/// The sentence is shown, [original] is not until Details is tapped.
Future<void> _behindDetails(WidgetTester t, String original) async {
  expect(_shown(t), contains(_sentence));
  expect(_shown(t), isNot(contains(original)));
  await t.tap(find.text('Details').last);
  await settle(t);
  final all = [
    _shown(t),
    ...t
        .widgetList<SelectableText>(find.byType(SelectableText))
        .map((w) => w.data ?? ''),
  ].join('\n');
  expect(all, contains(original));
}

Future<void> _end(WidgetTester t) async {
  await t.pumpWidget(const SizedBox());
  await t.pump(const Duration(seconds: 60));
}

void main() {
  testWidgets('a full screen: the logs the computer could not read', (t) async {
    await _open(
      t,
      const LogsPage(device: _mac, projectId: 'p1', services: ['api']),
      'project_logs',
      {'ok': false, 'error': 'open .logs/api: permission denied'},
    );
    await _behindDetails(t, 'open .logs/api: permission denied');
    await _end(t);
  });

  testWidgets('a snack bar: a git command that failed', (t) async {
    await _open(
      t,
      const ChangesScreen(device: _mac, project: _project),
      'git_stage',
      {'ok': false, 'error': 'fatal: Unable to create index.lock'},
    );
    await t.tap(find.byIcon(Icons.check_box_outline_blank_rounded).last);
    await settle(t);
    expect(find.byType(SnackBar), findsOneWidget);
    await _behindDetails(t, 'fatal: Unable to create index.lock');
    await _end(t);
  });

  testWidgets('a list the app cannot read is not shown as a Dart error', (
    t,
  ) async {
    await _open(t, const AttentionScreen(), 'crew_attention', {
      'ok': true,
      'data': {'entries': 'nope'},
    });
    expect(_shown(t), isNot(contains('Bad state')));
    await _behindDetails(t, 'crew_attention: not a list');
    await _end(t);
  });

  testWidgets(
    'a short reason of the computer is read without opening anything',
    (t) async {
      await _open(
        t,
        const LogsPage(device: _mac, projectId: 'p1', services: ['api']),
        'project_logs',
        {'ok': false, 'error': 'this project is not running'},
      );
      expect(_shown(t), contains('That didn\'t work.'));
      expect(_shown(t), contains('This project is not running'));
      expect(find.text('Details'), findsNothing);
      await _end(t);
    },
  );

  testWidgets('a link the system cannot open', (t) async {
    const channel = MethodChannel('plugins.flutter.io/url_launcher');
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (c) {
      if (c.method != 'launch') return Future.value(true);
      throw PlatformException(
        code: 'ACTIVITY_NOT_FOUND',
        message: 'no handler',
      );
    });
    addTearDown(
      () => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        channel,
        null,
      ),
    );
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        home: const Scaffold(
          body: AtlasMarkdown(
            'See the [docs](mailto:a@b.co).',
            selectable: false,
          ),
        ),
      ),
    );
    TapGestureRecognizer? tap;
    void walk(InlineSpan s) {
      if (s is! TextSpan) return;
      if (s.recognizer case final TapGestureRecognizer r) tap = r;
      s.children?.forEach(walk);
    }

    for (final r in t.widgetList<RichText>(find.byType(RichText))) {
      walk(r.text);
    }
    tap!.onTap!();
    await settle(t);
    expect(_shown(t), contains("Couldn't open"));
    expect(_shown(t), isNot(contains('no handler')));
    await t.tap(find.text('Details'));
    await settle(t);
    expect(
      t.widgetList<SelectableText>(find.byType(SelectableText)).single.data,
      contains('no handler'),
    );
    await _end(t);
  });
}
