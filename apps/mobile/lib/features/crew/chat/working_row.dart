/// The working row ("Reviewer is working, 12s") above the composer while a task runs.
library;

import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/typing_dots.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';

/// The height [CrewmateWorkingRow] takes at the reader's text size: reserved under the thread so the row appears and goes away
/// without the thread moving, and never covers the last card at the largest text sizes.
double workingRowHeight(BuildContext context) =>
    max(40.0, MediaQuery.textScalerOf(context).scale(12) * 1.5 + Space.xs);

class CrewmateWorkingRow extends StatelessWidget {
  const CrewmateWorkingRow({
    super.key,
    required this.crewmate,
    required this.since,
  });
  final CrewmateEntry crewmate;
  final int? since;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final elapsed = since == null
        ? ''
        : ' · ${crewElapsed(since!, DateTime.now())}';
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.md, 0, Space.md, Space.xs),
      child: Row(
        children: [
          Crewmate(
            seed: crewmate.id,
            look: crewmate.look,
            state: CrewState.working,
            size: 30,
          ),
          const SizedBox(width: Space.sm),
          Flexible(
            child: Text(
              context.l10n.mobile_crew_chat_working_row_working(
                crewmate.name,
                elapsed,
              ),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.accent, fontWeight: FontWeight.w600),
            ),
          ),
          const SizedBox(width: Space.sm),
          TypingDots(color: c.accent),
        ],
      ),
    );
  }
}
