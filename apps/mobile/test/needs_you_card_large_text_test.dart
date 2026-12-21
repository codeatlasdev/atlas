// The Captain's call card at the reader's text size (#1410): the crewmate's name keeps its words whole ("Nightly", never
// "Nig" / "htly") next to the mode pill. When name and pill do not fit one line the pill goes under the name.
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/list/needs_you_card.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_badge.dart';

import 'support/demo_harness.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

Future<void> _pump(WidgetTester t, String name, {required double scale}) async {
  final entry = CrewmateEntry.fromJson({
    'id': 'c1',
    'name': name,
    'role': 'r',
    'agent': 'claude',
    'approval': 'ask',
    'state': 'needs_you',
    'pending_approval': {
      'req': 'r1',
      'pane_key': 'crew:c1:t1',
      'tool_name': 'Bash',
      'tool_input': {'command': 'rm -rf dist'},
    },
  });
  final CrewEntry e = (
    crewmate: entry,
    device: _mac,
    hostName: 'demo',
    online: true,
  );
  await t.binding.setSurfaceSize(const Size(393, 1200));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  await t.pumpWidget(
    demoWrap(
      Scaffold(
        body: SingleChildScrollView(
          child: NeedsYouCard(
            entry: e,
            onAnswer: (_) async {},
            onAnswerTask: (_) {},
            onTap: () {},
          ),
        ),
      ),
      [_mac],
    ),
  );
  await settle(t);
}

/// The name's width minus the width of its longest word: negative when a word is broken inside ("Nig" / "htly").
double _roomForWord(WidgetTester t, String name) {
  final p = t.renderObject<RenderParagraph>(find.text(name));
  return p.size.width - p.getMinIntrinsicWidth(double.infinity);
}

void main() {
  for (final name in ['Nightly', 'Backend reviewer']) {
    // 2x: the test font is far wider than the app's own, so at 3x even "Nightly" alone would not fit the line.
    testWidgets('the name "$name" keeps its words whole at 2x text', (t) async {
      await _pump(t, name, scale: 2.0);
      expect(_roomForWord(t, name), greaterThanOrEqualTo(0));
      expect(t.takeException(), isNull);
    });
  }

  testWidgets('at 3x the mode pill goes under the name', (t) async {
    await _pump(t, 'Nightly', scale: 3.0);
    final nameBox = t.getRect(find.text('Nightly'));
    final pill = t.getRect(find.byType(ModeBadge));
    expect(pill.top, greaterThanOrEqualTo(nameBox.bottom));
  });

  testWidgets('at the default size the pill stays beside the name', (t) async {
    await _pump(t, 'Nightly', scale: 1.0);
    final nameBox = t.getRect(find.text('Nightly'));
    final pill = t.getRect(find.byType(ModeBadge));
    expect(pill.center.dy, closeTo(nameBox.center.dy, 6));
    expect(pill.left, greaterThan(nameBox.right));
  });
}
