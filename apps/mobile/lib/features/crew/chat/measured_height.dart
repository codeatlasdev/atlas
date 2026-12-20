/// Reports how tall its child is, now and whenever that changes: for the thread, which scrolls behind a composer whose height
/// belongs to the reader's text size (and to what is typed in it) and must leave room for all of it.
library;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

class MeasuredHeight extends StatefulWidget {
  const MeasuredHeight({
    super.key,
    required this.onHeight,
    required this.child,
  });

  /// Called after layout, outside the frame's build, with the child's new height.
  final ValueChanged<double> onHeight;
  final Widget child;

  @override
  State<MeasuredHeight> createState() => _MeasuredHeightState();
}

class _MeasuredHeightState extends State<MeasuredHeight> {
  double? _last;
  bool _scheduled = false;

  void _measure() {
    if (_scheduled) return;
    _scheduled = true;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      _scheduled = false;
      if (!mounted) return;
      final box = context.findRenderObject();
      if (box is! RenderBox || !box.hasSize) return;
      final h = box.size.height;
      if (_last != null && (h - _last!).abs() < .5) return;
      _last = h;
      widget.onHeight(h);
    });
  }

  @override
  Widget build(BuildContext context) {
    _measure();
    return NotificationListener<SizeChangedLayoutNotification>(
      onNotification: (_) {
        _measure();
        return false;
      },
      child: SizeChangedLayoutNotifier(child: widget.child),
    );
  }
}
