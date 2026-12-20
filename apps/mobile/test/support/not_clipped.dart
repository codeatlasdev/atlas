/// A text that was given less height than its lines need is cut off (the pill around it clips it): the check that finds
/// it in a widget test, which lays text out at any scale but never draws a frame to look at.
library;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';

void expectNotClipped(WidgetTester t, Finder text, {String? reason}) {
  final p = t.renderObject<RenderParagraph>(text);
  final need = p.getMaxIntrinsicHeight(p.size.width);
  expect(
    p.size.height,
    greaterThanOrEqualTo(need - 0.5),
    reason: reason ?? '"${p.text.toPlainText()}" is cut off',
  );
}
