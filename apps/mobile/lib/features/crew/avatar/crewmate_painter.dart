/// Draws a crewmate: the globe shell, face, eyes and hat from the desktop's SVG, at a [CrewPose].
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:path_parsing/path_parsing.dart';

import 'package:atlas_mobile/features/crew/avatar/crew_shell_paths.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';

class CrewPose {
  const CrewPose({
    required this.y,
    required this.rotation,
    required this.sx,
    required this.sy,
    required this.gaze,
    required this.blink,
    required this.hatTip,
    required this.time,
  });
  static const rest = CrewPose(
    y: 0,
    rotation: 0,
    sx: 1,
    sy: 1,
    gaze: Offset.zero,
    blink: false,
    hatTip: 0,
    time: 0,
  );
  final double y, rotation, sx, sy, hatTip, time;
  final Offset gaze;
  final bool blink;
}

Path _p(String d) {
  final path = Path();
  writeSvgPathDataToPath(d, _Proxy(path));
  return path;
}

class _Proxy extends PathProxy {
  _Proxy(this.p);
  final Path p;
  @override
  void moveTo(double x, double y) => p.moveTo(x, y);
  @override
  void lineTo(double x, double y) => p.lineTo(x, y);
  @override
  void cubicTo(double a, double b, double c, double d, double e, double f) =>
      p.cubicTo(a, b, c, d, e, f);
  @override
  void close() => p.close();
}

final _shell = (() {
  final p = Path();
  for (final d in crewShellPaths) {
    p.addPath(_p(d), Offset.zero);
  }
  return p;
})();

const _ink = Color(0xFF14142B);
const _strawEdge = Color(0xFFB8872E);

class CrewmatePainter extends CustomPainter {
  CrewmatePainter({
    required this.look,
    required this.state,
    required this.motion,
    required this.detailed,
    required this.zColor,
  }) : super(repaint: motion);

  final CrewLook look;
  final CrewState state;
  final ValueNotifier<CrewPose> motion;
  final bool detailed;
  final Color zColor;

  /// The hat's, bill's, pupils' and cheeks' colours: painted, else each piece's own.
  late final CrewPaint _paint = look.resolvePaint();

  static Paint fill(Color c) => Paint()..color = c;
  static Paint stroke(Color c, double w) => Paint()
    ..color = c
    ..style = PaintingStyle.stroke
    ..strokeWidth = w
    ..strokeCap = StrokeCap.round
    ..strokeJoin = StrokeJoin.round;

  @override
  void paint(Canvas canvas, Size size) {
    final p = motion.value;
    final asleep = state == CrewState.offline;
    // viewBox -90 -170 608 608
    canvas.scale(size.width / 608);
    canvas.translate(90, 170);

    // Ground shadow: shrinks as the body rises.
    final lift = 1 + p.y / 160;
    canvas.drawOval(
      Rect.fromCenter(
        center: const Offset(214, 432),
        width: 300 * lift,
        height: 32 * lift,
      ),
      fill(
        Colors.black.withValues(alpha: (0.22 * (1 + p.y / 120)).clamp(0, 1)),
      ),
    );

    canvas.save();
    canvas.translate(0, p.y);
    canvas.translate(214, 300);
    canvas.rotate(p.rotation * math.pi / 180);
    canvas.translate(-214, -300);
    canvas.translate(214, 426);
    canvas.scale(p.sx, p.sy);
    canvas.translate(-214, -426);

    if (asleep) {
      canvas.saveLayer(
        null,
        Paint()
          ..colorFilter = const ColorFilter.matrix(<double>[
            0.42, 0.5, 0.08, 0, 0, //
            0.32, 0.6, 0.08, 0, 0, //
            0.32, 0.5, 0.18, 0, 0, //
            0, 0, 0, 0.6, 0,
          ]),
      );
    }

    // Shell: radial gradient lit from the top left, then the globe tiles.
    canvas.drawCircle(
      const Offset(214, 213),
      206,
      Paint()
        ..shader =
            RadialGradient(
              center: const Alignment(-0.24, -0.4),
              radius: 0.75,
              colors: [
                shade(look.color, 0.35),
                look.color,
                shade(look.color, -0.35),
              ],
              stops: const [0, 0.55, 1],
            ).createShader(
              Rect.fromCircle(center: const Offset(214, 213), radius: 206),
            ),
    );
    if (detailed) {
      canvas.drawPath(
        _shell,
        fill(shade(look.color, 0.22).withValues(alpha: 0.55)),
      );
    }

    // Cheeks.
    for (final cx in [146.0, 282.0]) {
      canvas.drawOval(
        Rect.fromCenter(center: Offset(cx, 250), width: 52, height: 30),
        fill(_paint.cheeks.withValues(alpha: 0x59 / 255)),
      );
    }

    _eyesPaint(canvas, p, asleep);

    // Mouth: a duck bill is the mouth, open when the crewmate needs you.
    if (look.bill) {
      _bill(canvas, p, open: state == CrewState.needsYou && !asleep);
    } else if (state == CrewState.needsYou) {
      canvas.drawOval(
        Rect.fromCenter(center: const Offset(214, 272), width: 28, height: 34),
        fill(_ink),
      );
    } else if (asleep) {
      canvas.drawLine(
        const Offset(198, 268),
        const Offset(230, 268),
        stroke(_ink, 10),
      );
    } else {
      canvas.drawPath(_p('M190 262 Q214 286 238 262'), stroke(_ink, 10));
    }

    canvas.save();
    canvas.translate(214, 60);
    canvas.rotate(p.hatTip * math.pi / 180);
    canvas.translate(-214, -60);
    _hat(canvas, p);
    canvas.restore();

    if (asleep) canvas.restore();
    canvas.restore();

    if (asleep) _zzz(canvas, p.time);
  }

  void _eyesPaint(Canvas canvas, CrewPose p, bool asleep) {
    final ink = _paint.eyes;
    final px = p.gaze.dx * 14, py = p.gaze.dy * 10;
    canvas.save();
    if (p.blink) {
      canvas.translate(0, 196);
      canvas.scale(1, 0.08);
      canvas.translate(0, -196);
    }
    if (asleep) {
      canvas.drawPath(
        _p('M140 196 Q170 214 200 196 M228 196 Q258 214 288 196'),
        stroke(ink, 12),
      );
    } else {
      switch (look.eyes) {
        case 'dots':
          for (final cx in [174.0, 254.0]) {
            canvas.drawOval(
              Rect.fromCenter(
                center: Offset(cx + px, 196 + py),
                width: 38,
                height: 52,
              ),
              fill(ink),
            );
            canvas.drawCircle(
              Offset(cx + 6 + px, 186 + py),
              7,
              fill(Colors.white),
            );
          }
        case 'happy':
          canvas.save();
          canvas.translate(px * 0.6, py * 0.6);
          canvas.drawPath(
            _p('M144 206 Q172 166 200 206 M228 206 Q256 166 284 206'),
            stroke(ink, 14),
          );
          canvas.restore();
        case 'visor':
          canvas.drawRRect(
            RRect.fromLTRBR(112, 160, 316, 232, const Radius.circular(36)),
            fill(ink),
          );
          final glow = fill(shade(look.color, 0.6));
          for (final x in [150.0, 248.0]) {
            canvas.drawRRect(
              RRect.fromLTRBR(
                x + px * 1.6,
                178 + py * 0.8,
                x + 30 + px * 1.6,
                214 + py * 0.8,
                const Radius.circular(12),
              ),
              glow,
            );
          }
        case 'cyclops':
          canvas.drawCircle(const Offset(214, 192), 54, fill(Colors.white));
          canvas.drawCircle(
            Offset(214 + px * 1.4, 196 + py * 1.2),
            26,
            fill(ink),
          );
          canvas.drawCircle(
            Offset(224 + px * 1.4, 184 + py * 1.2),
            8,
            fill(Colors.white),
          );
        default: // round, sleepy
          final lid = look.eyes == 'sleepy' ? 8.0 : 0.0;
          for (final cx in [170.0, 258.0]) {
            canvas.drawCircle(Offset(cx, 195), 36, fill(Colors.white));
            canvas.drawCircle(Offset(cx + px, 198 + py + lid), 18, fill(ink));
            canvas.drawCircle(
              Offset(cx + 7 + px, 190 + py + lid),
              6,
              fill(Colors.white),
            );
          }
          if (look.eyes == 'sleepy') {
            canvas.drawPath(
              _p('M128 190 Q170 146 212 190 Z M216 190 Q258 146 300 190 Z'),
              fill(shade(look.color, -0.1)),
            );
          }
      }
    }
    canvas.restore();
  }

  /// CrewmateFaceGear.svelte's duck bill (and scar), same paths.
  void _bill(Canvas canvas, CrewPose p, {required bool open}) {
    final f = _paint.face!;
    final bill = f.main;
    final dark = shade(bill, -0.2);
    final low = shade(bill, -0.1);
    canvas.save();
    canvas.translate(p.gaze.dx * 14 * 0.25 * 0.6, p.gaze.dy * 10 * 0.25 * 0.4);
    if (open) {
      final jaw = _p('M146 278 Q214 372 282 278 Q214 298 146 278 Z');
      canvas.drawPath(jaw, fill(low));
      canvas.drawPath(jaw, stroke(dark, 5));
      canvas.drawPath(
        _p('M162 284 Q214 350 266 284 Q214 300 162 284 Z'),
        fill(look.face == 'duckbill' ? f.accent : const Color(0xFF7A1F2B)),
      );
    } else {
      final jaw = _p('M150 276 Q214 322 278 276 Q214 296 150 276 Z');
      canvas.drawPath(jaw, fill(low));
      canvas.drawPath(jaw, stroke(dark, 5));
    }
    final top = _p(
      'M128 252 Q126 214 214 212 Q302 214 300 252 Q298 292 214 294 Q130 292 128 252 Z',
    );
    canvas.drawPath(top, fill(bill));
    canvas.drawPath(top, stroke(dark, 6));
    for (final x in [190.0, 238.0]) {
      canvas.drawOval(
        Rect.fromCenter(center: Offset(x, 234), width: 14, height: 10),
        fill(dark),
      );
    }
    canvas.drawOval(
      Rect.fromCenter(center: const Offset(166, 228), width: 48, height: 14),
      fill(Colors.white.withValues(alpha: 0.35)),
    );
    canvas.restore();
    if (look.face == 'duckbill-scar') {
      final scar = f.accent.withValues(alpha: 0.85);
      canvas.drawPath(_p('M298 242 L334 220'), stroke(scar, 6));
      canvas.drawPath(
        _p('M306 226 L314 242 M320 218 L328 234'),
        stroke(scar, 5),
      );
    }
  }

  void _hat(Canvas canvas, CrewPose p) {
    final h = _paint.hat;
    if (h == null) return;
    // The piece's main and accent colour; every other tone is the piece's own unpainted, else a shade of the painted one.
    final m = h.main, a = h.accent;
    switch (look.hat) {
      case 'straw':
        final edge = h.fromMain(_strawEdge, -0.29);
        canvas.save();
        canvas.translate(214, 40);
        canvas.rotate(-5 * math.pi / 180);
        canvas.translate(-214, -40);
        canvas.drawPath(_p('M84 56 Q214 -72 344 56 Z'), fill(m));
        final weave = stroke(edge.withValues(alpha: 0.42), 3.5);
        for (final d in [
          'M114 42 Q152 -4 174 -44',
          'M162 22 Q200 -20 214 -58',
          'M210 12 Q250 -24 260 -54',
        ]) {
          canvas.drawPath(_p(d), weave);
        }
        canvas.drawPath(
          _p('M214 -72 Q198 -24 196 56'),
          stroke(edge.withValues(alpha: 0.32), 2),
        );
        final brim = Rect.fromCenter(
          center: const Offset(214, 56),
          width: 356,
          height: 48,
        );
        canvas.drawOval(brim, fill(m));
        canvas.drawOval(brim, stroke(edge, 3.5));
        canvas.drawPath(_p('M84 56 Q214 -72 344 56'), stroke(edge, 3));
        canvas.drawPath(
          _p('M92 46 Q214 16 336 46'),
          stroke(a.withValues(alpha: 0.88), 11),
        );
        canvas.restore();
      case 'cap':
        canvas.drawPath(_p('M70 78 Q214 -96 358 78 Q214 46 70 78 Z'), fill(m));
        canvas.drawPath(_p('M300 64 Q412 44 452 80 Q376 98 296 84 Z'), fill(a));
        canvas.drawCircle(const Offset(214, -10), 12, fill(a));
      case 'beanie':
        canvas.drawPath(_p('M66 92 Q214 -120 362 92 Z'), fill(m));
        canvas.drawPath(
          _p('M58 96 Q214 40 370 96 L364 130 Q214 74 64 130 Z'),
          fill(h.fromMain(const Color(0xFFD97706), -0.15)),
        );
        canvas.drawCircle(
          Offset(214 + math.sin(p.time * 2.6) * 6, -22),
          30,
          fill(a),
        );
      case 'tophat':
        canvas.save();
        canvas.translate(214, 40);
        canvas.rotate(-6 * math.pi / 180);
        canvas.translate(-214, -40);
        canvas.drawRRect(
          RRect.fromLTRBR(122, -132, 306, 38, const Radius.circular(14)),
          fill(m),
        );
        canvas.drawRect(const Rect.fromLTRB(122, 2, 306, 28), fill(a));
        canvas.drawOval(
          Rect.fromCenter(
            center: const Offset(214, 40),
            width: 344,
            height: 52,
          ),
          fill(h.fromMain(const Color(0xFF27272A), 0.06)),
        );
        canvas.restore();
      case 'crown':
        final crown = _p(
          'M112 56 L96 -58 L158 -4 L214 -86 L270 -4 L332 -58 L316 56 Q214 34 112 56 Z',
        );
        canvas.drawPath(crown, fill(m));
        canvas.drawPath(
          crown,
          stroke(h.fromMain(const Color(0xFFCA8A04), -0.25), 6),
        );
        // The side gems keep their own colours until the accent is painted (look.ts: accent == the stock gem red).
        final stockGems = a == const Color(0xFFEF4444);
        canvas.drawCircle(const Offset(214, 22), 14, fill(a));
        canvas.drawCircle(
          const Offset(150, 30),
          10,
          fill(stockGems ? const Color(0xFF22C55E) : shade(a, 0.3)),
        );
        canvas.drawCircle(
          const Offset(278, 30),
          10,
          fill(stockGems ? const Color(0xFF3B82F6) : shade(a, -0.3)),
        );
      case 'party':
        canvas.save();
        canvas.translate(214, 40);
        canvas.rotate(14 * math.pi / 180);
        canvas.translate(-214, -40);
        canvas.drawPath(
          _p('M146 44 L214 -146 L282 44 Q214 28 146 44 Z'),
          fill(m),
        );
        final band = fill(a.withValues(alpha: 0xE6 / 255));
        canvas.drawPath(_p('M170 -24 L258 -24 L268 4 L160 4 Z'), band);
        canvas.drawPath(_p('M194 -86 L234 -86 L242 -64 L186 -64 Z'), band);
        canvas.drawCircle(
          const Offset(214, -150),
          18,
          fill(
            a == const Color(0xFFFDE047)
                ? const Color(0xFFA5F3FC)
                : shade(a, 0.5),
          ),
        );
        canvas.restore();
      case 'wizard':
        canvas.drawPath(
          _p('M128 46 Q190 -40 228 -170 Q248 -60 300 46 Z'),
          fill(m),
        );
        canvas.drawOval(
          Rect.fromCenter(
            center: const Offset(214, 46),
            width: 340,
            height: 52,
          ),
          fill(h.fromMain(const Color(0xFF5B21B6), -0.16)),
        );
        final tw = 0.9 + math.sin(p.time * 2.8) * 0.1;
        canvas.save();
        canvas.translate(214, -14);
        canvas.scale(tw);
        canvas.translate(-214, 14);
        canvas.drawPath(
          _p(
            'M214 -40 l9 20 21 3 -16 14 5 21 -19 -11 -19 11 5 -21 -16 -14 21 -3 Z',
          ),
          fill(a),
        );
        canvas.restore();
      case 'headphones':
        canvas.drawPath(
          _p('M30 210 Q24 -44 214 -44 Q404 -44 398 210'),
          stroke(h.fromMain(const Color(0xFF27272A), -0.38), 28)
            ..strokeCap = StrokeCap.butt,
        );
        final cup = fill(m);
        canvas.drawRRect(
          RRect.fromLTRBR(-14, 148, 50, 272, const Radius.circular(28)),
          cup,
        );
        canvas.drawRRect(
          RRect.fromLTRBR(378, 148, 442, 272, const Radius.circular(28)),
          cup,
        );
        final light = fill(a);
        canvas.drawRRect(
          RRect.fromLTRBR(4, 170, 20, 250, const Radius.circular(8)),
          light,
        );
        canvas.drawRRect(
          RRect.fromLTRBR(408, 170, 424, 250, const Radius.circular(8)),
          light,
        );
      case 'antenna':
        canvas.drawPath(_p('M214 14 Q210 -40 222 -92'), stroke(m, 12));
        final beacon = 0.72 + math.sin(p.time * 3.9) * 0.28;
        canvas.drawCircle(
          const Offset(222, -100),
          24,
          fill(a.withValues(alpha: beacon)),
        );
      case 'bicorne':
        final edge = h.fromMain(const Color(0xFFB89A5E), -0.35);
        canvas.save();
        canvas.translate(214, 40);
        canvas.rotate(-4 * math.pi / 180);
        canvas.translate(-214, -40);
        final hat = _p(
          'M20 74 Q60 -40 214 -62 Q368 -40 408 74 Q300 30 214 34 Q128 30 20 74 Z',
        );
        canvas.drawPath(hat, fill(m));
        canvas.drawPath(hat, stroke(edge, 5));
        canvas.drawLine(
          const Offset(214, -62),
          const Offset(214, 34),
          stroke(h.fromMain(const Color(0xFFD8C08A), -0.15), 4),
        );
        canvas.drawPath(
          _p('M70 40 Q120 -6 160 10 Q190 22 176 -20'),
          stroke(edge.withValues(alpha: 0x99 / 255), 4),
        );
        canvas.drawPath(
          _p('M240 20 Q290 -30 330 0 Q350 14 372 -4'),
          stroke(const Color(0xFFE5484D), 5),
        );
        canvas.drawPath(
          _p('M362 -16 l20 20 M382 -16 l-20 20'),
          stroke(const Color(0xFFE5484D), 6),
        );
        canvas.drawPath(
          _p('M20 74 Q214 4 408 74'),
          stroke(a.withValues(alpha: 0.9), 10),
        );
        canvas.drawCircle(const Offset(214, -10), 20, fill(a));
        canvas.drawCircle(const Offset(214, -10), 20, stroke(Colors.white, 5));
        canvas.drawPath(
          _p('M214 -26 L220 -10 L214 6 L208 -10 Z'),
          fill(Colors.white),
        );
        canvas.restore();
      case 'bandana':
        final band = _p(
          'M40 110 Q50 -20 214 -26 Q378 -20 388 110 Q214 60 40 110 Z',
        );
        canvas.drawPath(band, fill(m));
        canvas.drawPath(band, fill(Colors.black.withValues(alpha: 0.18)));
        final dot = fill(a.withValues(alpha: 0.85));
        for (final (x, y, r) in [
          (120.0, 40.0, 9.0),
          (180.0, 10.0, 9.0),
          (250.0, 10.0, 9.0),
          (310.0, 40.0, 9.0),
          (214.0, 60.0, 9.0),
          (150.0, 70.0, 7.0),
          (280.0, 70.0, 7.0),
        ]) {
          canvas.drawCircle(Offset(x, y), r, dot);
        }
        final knot = fill(shade(m, -0.3));
        canvas.drawCircle(const Offset(392, 96), 20, knot);
        canvas.drawPath(
          _p('M392 96 l70 -10 l-20 40 Z M392 96 l54 50 l-42 8 Z'),
          knot,
        );
      case 'kerchief':
        // CrewmateHat.svelte's dark bandana over green hair, same paths.
        final hair = fill(a);
        canvas.drawPath(_p('M44 132 l-16 34 l34 -16 l-4 30 l26 -36 Z'), hair);
        canvas.drawPath(_p('M384 132 l16 34 l-34 -16 l4 30 l-26 -36 Z'), hair);
        canvas.drawPath(
          _p('M38 132 Q40 -34 214 -40 Q388 -34 390 132 Q214 88 38 132 Z'),
          fill(m),
        );
        canvas.drawPath(
          _p('M38 132 Q214 88 390 132'),
          stroke(shade(m, 0.11), 12),
        );
        canvas.drawPath(
          _p('M110 40 Q160 -6 214 -14'),
          stroke(shade(m, 0.21).withValues(alpha: 0.6), 10),
        );
        final tie = fill(shade(m, 0.04));
        canvas.drawCircle(const Offset(52, 104), 22, tie);
        canvas.drawPath(_p('M52 104 l-74 -22 l10 40 Z'), tie);
        canvas.drawPath(_p('M52 104 l-58 34 l36 18 Z'), fill(m));
    }
  }

  void _zzz(Canvas canvas, double t) {
    for (final (i, x, y, s) in [
      (0, 390.0, 40.0, 70.0),
      (1, 440.0, -20.0, 54.0),
      (2, 480.0, -70.0, 40.0),
    ]) {
      final k = ((t / 3) + i * 0.3) % 1;
      final alpha = k < 0.2 ? k / 0.2 * 0.7 : 0.7 * (1 - (k - 0.2) / 0.8);
      final tp = TextPainter(
        text: TextSpan(
          // i18n-ignore: illustration or code highlighting, not app text
          text: 'z',
          style: TextStyle(
            fontSize: s,
            fontWeight: FontWeight.w700,
            color: zColor.withValues(alpha: alpha),
          ),
        ),
        textDirection: TextDirection.ltr,
      )..layout();
      tp.paint(canvas, Offset(x, y - s - k * 60));
    }
  }

  @override
  bool shouldRepaint(CrewmatePainter old) =>
      old.look != look || old.state != state || old.detailed != detailed;
}
