import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// omp's slash commands the phone can send; `/goal` needs text.
List<(String, String, bool)> _ompCommands(AppLocalizations l) => [
  ('/compact', l.mobile_agents_chat_command_sheet_compact_context, false),
  ('/new', l.mobile_agents_chat_command_sheet_start_new_session, false),
  ('/goal', l.mobile_agents_chat_command_sheet_set_goal_agent, true),
  ('/export', l.mobile_agents_chat_command_sheet_export_session, false),
];

/// The sheet of omp's slash commands: the picked command and whether it needs text, or
/// `null` when dismissed.
Future<(String, bool)?> showOmpCommands(BuildContext context) =>
    showModalBottomSheet<(String, bool)>(
      context: context,
      showDragHandle: true,
      backgroundColor: AtlasColors.of(context).overlay,
      builder: (ctx) {
        final c = AtlasColors.of(ctx);
        return SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, Space.lg),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  context.l10n.mobile_agents_chat_chat_composer_commands,
                  style: Theme.of(ctx).textTheme.titleMedium,
                ),
                const SizedBox(height: Space.md),
                Wrap(
                  spacing: Space.sm,
                  runSpacing: Space.sm,
                  children: [
                    for (final (cmd, hint, arg) in _ompCommands(context.l10n))
                      ActionChip(
                        label: Text(arg ? '$cmd …' : cmd),
                        tooltip: hint,
                        backgroundColor: c.base,
                        side: BorderSide(color: c.borderSubtle),
                        labelStyle: Theme.of(context).textTheme.bodyMedium!
                            .copyWith(
                              fontFamily: monoFamily,
                              fontFamilyFallback: monoFallback,
                            ),
                        onPressed: () => Navigator.pop(ctx, (cmd, arg)),
                      ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
