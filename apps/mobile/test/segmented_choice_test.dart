// The shared segmented control at the reader's text size (#1391): a label is never cut to "Pad…". When the options do not
// fit side by side (the largest text, a long translation, a narrow phone) they stack, one full-width row each, and the
// choice still works.
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/profile/profile_rows.dart';

const _pt = [('crew', 'Padrão'), ('on', 'Ativado'), ('off', 'Desativado')];
const _en = [('crew', 'Crew default'), ('on', 'On'), ('off', 'Off')];

Future<void> _pump(
  WidgetTester t,
  List<(String, String)> options, {
  required double scale,
  double width = 393,
  String value = 'crew',
  void Function(String)? onChanged,
}) async {
  await t.binding.setSurfaceSize(Size(width, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(t.platformDispatcher.clearAllTestValues);
  await t.pumpWidget(
    MaterialApp(
      theme: atlasTheme(),
      home: Scaffold(
        body: Padding(
          padding: const EdgeInsets.all(24),
          child: SegmentedChoice(
            options: options,
            value: value,
            onChanged: onChanged,
          ),
        ),
      ),
    ),
  );
}

/// The labels the reader cannot read in full (cut with an ellipsis or wrapped).
List<String> _cut(WidgetTester t, List<(String, String)> options) => [
  for (final (_, label) in options)
    if (t.renderObject<RenderParagraph>(find.text(label)).didExceedMaxLines)
      label,
];

void main() {
  for (final (name, options) in [('pt-BR', _pt), ('English', _en)]) {
    for (final scale in [1.0, 2.0, 3.0]) {
      testWidgets('no label is cut at ${scale}x text ($name)', (t) async {
        await _pump(t, options, scale: scale);
        expect(_cut(t, options), isEmpty);
        expect(t.takeException(), isNull);
      });
    }
  }

  testWidgets('side by side while they fit, stacked when they do not', (
    t,
  ) async {
    // (The test font is as wide as it is tall, so short labels stand for the ones that fit on a real phone.)
    const short = [('crew', 'Crew'), ('on', 'On'), ('off', 'Off')];
    await _pump(t, short, scale: 1);
    final side = [for (final (_, l) in short) t.getTopLeft(find.text(l))];
    expect(side[0].dy, side[1].dy, reason: 'one row at the default size');

    await _pump(t, _pt, scale: 3);
    final stacked = [for (final (_, l) in _pt) t.getTopLeft(find.text(l))];
    expect(stacked[0].dy, lessThan(stacked[1].dy));
    expect(stacked[1].dy, lessThan(stacked[2].dy));
  });

  testWidgets('a stacked option is as tall as a touch target', (t) async {
    await _pump(t, _pt, scale: 3);
    for (final (_, label) in _pt) {
      final row = find.ancestor(
        of: find.text(label),
        matching: find.byType(GestureDetector),
      );
      expect(t.getSize(row.first).height, greaterThanOrEqualTo(44));
    }
  });

  testWidgets('tapping a stacked option chooses it', (t) async {
    final chosen = <String>[];
    await _pump(t, _pt, scale: 3, onChanged: chosen.add);
    await t.tap(find.text('Desativado'));
    await t.pump();
    expect(chosen, ['off']);
  });

  testWidgets('a narrow phone stacks even at the default size', (t) async {
    await _pump(t, _pt, scale: 1, width: 220);
    expect(_cut(t, _pt), isEmpty);
  });
}
