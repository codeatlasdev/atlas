import 'package:material_ui/material_ui.dart';
import 'package:path_parsing/path_parsing.dart';

// ── SVG path helper (same pattern as agent_logo.dart) ─────────────────────

Path _svgPath(String d) {
  final p = Path();
  writeSvgPathDataToPath(d, _PathProxy(p));
  return p;
}

class _PathProxy extends PathProxy {
  _PathProxy(this._p);
  final Path _p;
  @override
  void moveTo(double x, double y) => _p.moveTo(x, y);
  @override
  void lineTo(double x, double y) => _p.lineTo(x, y);
  @override
  void cubicTo(
    double x1,
    double y1,
    double x2,
    double y2,
    double x3,
    double y3,
  ) => _p.cubicTo(x1, y1, x2, y2, x3, y3);
  @override
  void close() => _p.close();
}

// ── ShipFlag icon (ShipFlag.svelte)  viewBox 32×32 ────────────────────────

/// The Atlas globe-with-straw-hat mark from ShipFlag.svelte.
/// [color] is `currentColor`; [accentColor] paints the hat band.
class ShipFlagIcon extends StatelessWidget {
  const ShipFlagIcon({
    super.key,
    required this.color,
    required this.accentColor,
    this.size = 32,
  });

  final Color color;
  final Color accentColor;
  final double size;

  @override
  Widget build(BuildContext context) => CustomPaint(
    size: Size(size, size),
    painter: _ShipFlagPainter(color: color, accentColor: accentColor),
  );
}

class _ShipFlagPainter extends CustomPainter {
  const _ShipFlagPainter({required this.color, required this.accentColor});
  final Color color;
  final Color accentColor;

  // Globe
  static final _longLeft = _svgPath(
    'M16 11 C12 13 10 17 10 20 C10 23 12 27 16 29',
  );
  static final _longRight = _svgPath(
    'M16 11 C20 13 22 17 22 20 C22 23 20 27 16 29',
  );
  static final _latitude = _svgPath('M7.2 20 Q16 17.5 24.8 20');
  // Hat
  static final _crownPath = _svgPath(
    'M10.5 13.5 C10.5 13.5 10.5 7.5 16 7.5 C21.5 7.5 21.5 13.5 21.5 13.5',
  );
  static final _band = _svgPath(
    'M11 12 C12.8 11.3 14.6 11 16 11 C17.4 11 19.2 11.3 21 12',
  );

  @override
  void paint(Canvas canvas, Size size) {
    final s = size.width / 32;
    canvas.save();
    canvas.scale(s, s);

    Paint stroke(Color c, double w) => Paint()
      ..color = c
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = w;

    Paint fill(Color c) => Paint()
      ..color = c
      ..style = PaintingStyle.fill;

    // Same visual weight as the `</>` glyph (2 px at 24): ~2.3 units at 32.
    const w = 2.3;
    const wThin = 1.7;

    // Globe circle
    canvas.drawCircle(const Offset(16, 20), 9, stroke(color, w));

    // Globe arcs
    canvas.drawPath(_longLeft, stroke(color, wThin));
    canvas.drawPath(_longRight, stroke(color, wThin));
    canvas.drawPath(_latitude, stroke(color, wThin));

    // Hat brim: narrower than the desktop mark so it reads at tab size.
    final brimRect = Rect.fromCenter(
      center: const Offset(16, 13.5),
      width: 17,
      height: 4.4,
    );
    canvas.drawOval(brimRect, fill(color.withValues(alpha: 0.15)));
    canvas.drawOval(brimRect, stroke(color, w));

    // Hat crown
    canvas.drawPath(_crownPath, fill(color.withValues(alpha: 0.12)));
    canvas.drawPath(_crownPath, stroke(color, w));

    // Hat band in accent colour
    canvas.drawPath(_band, stroke(accentColor, w));

    canvas.restore();
  }

  @override
  bool shouldRepaint(_ShipFlagPainter old) =>
      old.color != color || old.accentColor != accentColor;
}

