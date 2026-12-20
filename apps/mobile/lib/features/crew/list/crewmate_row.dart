/// The Crew tab's logbook row: avatar, name and time, the crewmate's last word beneath.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/crew/crew_budget.dart';
import 'package:atlas_mobile/features/crew/first_mate_sheet.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/inset_row.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_status.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_badge.dart';

class CrewmateRow extends StatelessWidget {
  const CrewmateRow({
    super.key,
    required this.entry,
    required this.showServer,
    required this.onTap,
    this.last = false,
  });

  final CrewEntry entry;
  final bool showServer;
  final VoidCallback onTap;

  /// The last row draws no divider under it.
  final bool last;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final crewmate = entry.crewmate;
    final state = CrewState.of(crewmate.state, online: entry.online);
    final when = crewTimeAgo(crewmate.last?.ts ?? 0, DateTime.now());
    final (preview, previewColor) = switch (state) {
      CrewState.working => ('working…', c.accent),
      CrewState.needsYou when crewmate.pendingApproval != null => (
        'waiting for your approval',
        c.warning,
      ),
      CrewState.needsYou => ('needs you', c.warning),
      // A state a newer crew server added reads as idle everywhere else; here it says why it looks so.
      _ when !crewmate.stateKnown => (
        context.l10n.mobile_crew_unknown_update,
        c.muted,
      ),
      _ => (crewPreview(crewmate.last?.text ?? ''), c.muted),
    };
    // Telegram's chat row: avatar, name and time on one line, the last message under
    // it, a hairline divider that starts after the avatar.
    // An archived crewmate stays listed, dimmed.
    return Opacity(
      opacity: crewmate.isArchived ? .55 : 1,
      child: InsetRow(
        onTap: entry.online ? onTap : null,
        last: last,
        leading: Crewmate(
          seed: crewmate.id,
          look: crewmate.look,
          state: state,
          size: 54,
          animate: state == CrewState.working || state == CrewState.needsYou,
        ),
        lines: [
          Row(
            children: [
              Expanded(
                child: Text(
                  crewmate.name,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.titleMedium!.copyWith(
                    fontWeight: FontWeight.w600,
                    color: entry.online ? c.text : c.muted,
                  ),
                ),
              ),
              if (crewmate.firstMate) ...[
                const SizedBox(width: Space.sm),
                const FirstMateBadge(),
              ],
              if (crewmate.overBudget) ...[
                const SizedBox(width: Space.sm),
                const OverBudgetBadge(),
              ],
              if (crewmate.statusLabel(context.l10n) != null) ...[
                const SizedBox(width: Space.sm),
                CrewmateStatusBadge(crewmate: crewmate),
              ],
              if (when.isNotEmpty)
                Text(
                  when,
                  style: Theme.of(context).textTheme.bodyMedium!
                      .copyWith(color: c.muted),
                ),
            ],
          ),
          const SizedBox(height: 3),
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: Text(
                  preview,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodyLarge!
                      .copyWith(height: 1.3, color: previewColor),
                ),
              ),
              if (state == CrewState.needsYou) ...[
                const SizedBox(width: Space.sm),
                Container(
                  margin: const EdgeInsets.only(top: 2),
                  width: 20,
                  height: 20,
                  decoration: BoxDecoration(
                    color: c.warning,
                    shape: BoxShape.circle,
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    '!',
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.ground, fontWeight: FontWeight.w800),
                  ),
                ),
              ],
            ],
          ),
          // The mode wherever the crewmate appears: amber for Bypass only, the server beside it when there are several.
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: Space.md,
              children: [
                ModeBadge(
                  mode: crewmate.mode,
                  fixed: !crewmate.approvalSupported,
                ),
                if (showServer && entry.hostName.isNotEmpty)
                  Text(
                    entry.hostName,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
