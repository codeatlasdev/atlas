import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/action/action_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

/// A `choose` or `input` card that is a question TO an end user of an app (#1394): the crew's members read it and whom it waits
/// for, and have nothing to pick or type (only that person answers it); they can still end the task.
class EndUserAction extends StatelessWidget {
  const EndUserAction({
    super.key,
    required this.action,
    required this.who,
    required this.busy,
    required this.onCancel,
  });

  final TaskAction action;

  /// "Eduardo (via Koatla)".
  final String who;
  final bool busy;
  final VoidCallback onCancel;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final muted = Theme.of(context).textTheme.bodySmall!.copyWith(
      color: c.muted,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(
          (action.kind == 'choose' ? action.question : action.label) ??
              context.l10n.mobile_crew_chat_action_input_title,
        ),
        if (action.kind == 'choose') ...[
          const SizedBox(height: Space.xs),
          for (final o in action.options) Text(o, style: muted),
        ] else
          ...actionReason(context, action),
        const SizedBox(height: Space.sm),
        Text(context.l10n.mobile_crew_people_waiting_for(who), style: muted),
        const SizedBox(height: Space.md),
        OutlinePillButton(
          label: context.l10n.mobile_crew_uncertain_cancel_task,
          onPressed: busy ? null : onCancel,
        ),
      ],
    );
  }
}
