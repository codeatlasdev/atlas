/// The header of a crew group on the Crew tab (#804, #685, #805): its name, the server it lives on, "Paused" while the
/// whole group is held, the button that pauses or resumes it (only on a crew server that can: `group_status`) and the
/// one that opens its instructions, secrets and defaults (`group_config`).
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/list/crew_group_config_sheet.dart';

class CrewGroupHeader extends ConsumerWidget {
  const CrewGroupHeader({
    super.key,
    required this.device,
    required this.hostName,
    required this.group,
  });
  final MacDevice device;
  final String hostName;
  final CrewGroup group;

  Future<void> _toggle(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    try {
      await setGroupPaused(ref, device, group.id, paused: !group.isPaused);
    } on Object catch (e) {
      messenger.showSnackBar(
        SnackBar(content: Text(l.mobile_crew_status_group_error(errorText(e)))),
      );
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final supported = ref.watch(groupStatusSupportedProvider(device));
    final configurable = ref.watch(groupConfigSupportedProvider(device));
    final text = Theme.of(context).textTheme.bodySmall!;
    final action = group.isPaused
        ? l.mobile_crew_status_group_resume(group.name)
        : l.mobile_crew_status_group_pause(group.name);
    return SectionHeader(
      group.name,
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (group.isPaused) ...[
            Container(
              padding: const EdgeInsets.symmetric(
                horizontal: Space.sm,
                vertical: 2,
              ),
              decoration: BoxDecoration(
                color: c.warning.withValues(alpha: .14),
                borderRadius: BorderRadius.circular(999),
              ),
              child: Text(
                l.mobile_crew_status_group_paused,
                style: text.copyWith(
                  color: c.warning,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const SizedBox(width: Space.sm),
          ],
          Text(hostName, style: text.copyWith(color: c.muted)),
          if (configurable)
            IconButton(
              tooltip: l.mobile_crew_status_group_config_open(group.name),
              visualDensity: VisualDensity.compact,
              icon: const Icon(Icons.tune_rounded),
              onPressed: () =>
                  showCrewGroupConfig(context, device: device, group: group),
            ),
          if (supported)
            IconButton(
              tooltip: action,
              visualDensity: VisualDensity.compact,
              icon: Icon(
                group.isPaused
                    ? Icons.play_circle_outline_rounded
                    : Icons.pause_circle_outline_rounded,
              ),
              onPressed: () => _toggle(context, ref),
            ),
        ],
      ),
    );
  }
}
