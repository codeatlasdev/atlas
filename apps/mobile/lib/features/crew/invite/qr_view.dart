/// A QR code drawn from the `qr` package's modules: the invite link, for someone to scan from the owner's screen.
library;

import 'package:flutter/widgets.dart';
import 'package:qr/qr.dart';

class QrView extends StatelessWidget {
  const QrView({super.key, required this.data, this.size = 180});
  final String data;
  final double size;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: size,
      height: size,
      color: const Color(0xFFFFFFFF),
      padding: const EdgeInsets.all(8),
      child: CustomPaint(
        painter: _QrPainter(
          QrImage(QrCode(payload: QrPayload.fromString(data))),
        ),
      ),
    );
  }
}

class _QrPainter extends CustomPainter {
  _QrPainter(this.image);
  final QrImage image;

  @override
  void paint(Canvas canvas, Size size) {
    final n = image.moduleCount;
    final cell = size.shortestSide / n;
    final paint = Paint()..color = const Color(0xFF000000);
    for (var y = 0; y < n; y++) {
      for (var x = 0; x < n; x++) {
        if (image.isDark(y, x)) {
          canvas.drawRect(
            Rect.fromLTWH(x * cell, y * cell, cell + 0.5, cell + 0.5),
            paint,
          );
        }
      }
    }
  }

  @override
  bool shouldRepaint(_QrPainter old) => old.image != image;
}
