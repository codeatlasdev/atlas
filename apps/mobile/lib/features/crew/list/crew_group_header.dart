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

  /// Asks for the group's repositories and sends them; a refusal (a bad URL) is a snackbar.
  Future<void> _editProjects(BuildContext context, WidgetRef ref) async {
    final l = context.l10n;
    final messenger = ScaffoldMessenger.of(context);
    final text = await showDialog<String>(
      context: context,
      builder: (_) => _ProjectsDialog(group: group),
    );
    if (text == null) return;
    try {
      await setGroupProjects(ref, device, group.id, parseGroupProjects(text));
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
          IconButton(
            tooltip: l.mobile_crew_status_group_projects(group.name),
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.edit_outlined),
            onPressed: () => _editProjects(context, ref),
          ),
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

/// The question of the group's repositories: it owns its text controller, so the closing animation never reads a
/// disposed one.
class _ProjectsDialog extends StatefulWidget {
  const _ProjectsDialog({required this.group});
  final CrewGroup group;

  @override
  State<_ProjectsDialog> createState() => _ProjectsDialogState();
}

class _ProjectsDialogState extends State<_ProjectsDialog> {
  late final _controller = TextEditingController(
    text: widget.group.projects.join(' '),
  );

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AlertDialog(
      title: Text(l.mobile_crew_status_group_projects_title(widget.group.name)),
      content: TextField(
        controller: _controller,
        autofocus: true,
        maxLines: 4,
        keyboardType: TextInputType.url,
        decoration: InputDecoration(
          helperText: l.mobile_crew_status_group_projects_hint,
          helperMaxLines: 3,
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.common_action_cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(context, _controller.text),
          child: Text(l.common_action_save),
        ),
      ],
    );
  }
}
