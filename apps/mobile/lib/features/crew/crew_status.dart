/// What a crewmate's status (`active`, `paused`, `archived`) looks like and says: the badge, the words of each
/// action and of what the server refuses. The status is one crewmate's; the crew-wide kill switch is `PauseCard`.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

extension CrewmateStatusWords on CrewmateEntry {
  /// "Paused" or "Archived"; null for an active crewmate and for a status this build does not know.
  String? statusLabel(AppLocalizations l) => switch (status) {
    'paused' => l.mobile_crew_status_paused,
    'archived' => l.mobile_crew_status_archived,
    _ => null,
  };
}

extension CrewmateStatusActionWords on CrewmateStatusAction {
  /// Resume is "Restore" for an archived crewmate.
  String label(AppLocalizations l, {required bool archived}) => switch (this) {
    CrewmateStatusAction.pause => l.mobile_crew_status_pause,
    CrewmateStatusAction.resume =>
      archived ? l.mobile_crew_status_restore : l.mobile_crew_status_resume,
    CrewmateStatusAction.archive => l.mobile_crew_status_archive,
  };

  IconData get icon => switch (this) {
    CrewmateStatusAction.pause => Icons.pause_circle_outline_rounded,
    CrewmateStatusAction.resume => Icons.play_circle_outline_rounded,
    CrewmateStatusAction.archive => Icons.inventory_2_outlined,
  };
}

/// The words for a refusal of a status command or of a task sent to a crewmate: hostd's coded refusal in the app's
/// language, else the server's own text.
String crewmateRefusalText(AppLocalizations l, Object error) {
  if (error is HostRefusal && error.code == crewmateArchived) {
    return l.mobile_crew_status_error_archived;
  }
  return l.mobile_crew_status_error_generic(errorText(error));
}

/// "Paused" / "Archived" next to a crewmate's name; nothing for an active crewmate.
class CrewmateStatusBadge extends StatelessWidget {
  const CrewmateStatusBadge({super.key, required this.crewmate});
  final CrewmateEntry crewmate;

  @override
  Widget build(BuildContext context) {
    final label = crewmate.statusLabel(context.l10n);
    if (label == null) return const SizedBox.shrink();
    final c = AtlasColors.of(context);
    final color = crewmate.isArchived ? c.muted : c.warning;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: Space.sm, vertical: 2),
      decoration: BoxDecoration(
        color: color.withValues(alpha: .14),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Text(
        label,
        style: Theme.of(context).textTheme.bodySmall!
            .copyWith(color: color, fontWeight: FontWeight.w600),
      ),
    );
  }
}
