import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';

/// A thread that has not arrived, drawn as one: a message, two steps, an answer.
class ThreadSkeleton extends StatelessWidget {
  const ThreadSkeleton({super.key});

  @override
  Widget build(BuildContext context) {
    Widget line(double width, {double height = 12}) => Padding(
      padding: const EdgeInsets.only(top: Space.sm),
      child: FractionallySizedBox(
        widthFactor: width,
        alignment: Alignment.centerLeft,
        child: SkeletonBlock(height: height),
      ),
    );
    return Skeleton(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(Space.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Align(
              alignment: Alignment.centerRight,
              child: FractionallySizedBox(
                widthFactor: .7,
                child: SkeletonBlock(height: 56),
              ),
            ),
            const SizedBox(height: Space.md),
            line(.5),
            line(.4),
            const SizedBox(height: Space.md),
            line(.95),
            line(.9),
            line(.6),
          ],
        ),
      ),
    );
  }
}
