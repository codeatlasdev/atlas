import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/text_scale.dart';
import 'package:atlas_mobile/core/protocol/agent_history.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';

/// The bar of an agent chat: logo, title and whose conversation it is (the main agent's, or that of the
/// subagent [sub] of the conversation called [parent]), the agent hub and, on the main agent, the terminal.
///
/// A null [onSwitch] means there is nothing to switch to; a null [onTerminal] hides the
/// button (a subagent has no terminal of its own).
PreferredSizeWidget agentChatAppBar(
  BuildContext context, {
  required AgentStatus status,
  required AgentHistory history,
  required String? sub,
  String? parent,
  required VoidCallback? onSwitch,
  required VoidCallback? onHub,
  required VoidCallback? onTerminal,
}) {
  final c = AtlasColors.of(context);
  final title =
      sub?.split('.').last ??
      agentTitle(
        context.l10n,
        status,
        historyTitle: history.title,
        firstPrompt: _firstPrompt(history),
      );
  final narrow = isNarrow(context);
  // Whose conversation this is; what it is doing is the line under the bar.
  final subtitle = sub != null
      ? context.l10n.mobile_agents_tab_subagent_of(parent ?? '')
      : [
          agentLabel(context.l10n, status.agent),
          if (!narrow) ?status.model,
        ].join(' · ');
  final canSwitch = onSwitch != null;
  return AppBar(
    titleSpacing: 0,
    // Two lines of text (title, state): the bar grows with the text size instead of
    // clipping the second one.
    toolbarHeight: math.max(
      kToolbarHeight,
      MediaQuery.textScalerOf(context)
              .scale(16 * 1.4 * (narrow ? 2 : 1) + 12 * 1.4) +
          16,
    ),
    title: InkWell(
      borderRadius: BorderRadius.circular(Space.radiusSm),
      onTap: onSwitch,
      child: Padding(
        padding: const EdgeInsets.symmetric(
          vertical: Space.xs,
          horizontal: Space.xs,
        ),
        child: Row(
          children: [
            // On a narrow phone the words need the room.
            if (!narrow) ...[
              AgentLogo(status.agent, size: 30),
              const SizedBox(width: Space.sm + 2),
            ],
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Row(
                    children: [
                      Flexible(
                        child: Text(
                          title,
                          maxLines: narrow ? 2 : 1,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.titleMedium!
                              .copyWith(fontWeight: FontWeight.w600),
                        ),
                      ),
                      if (canSwitch)
                        Icon(Icons.unfold_more, size: 16, color: c.faint),
                    ],
                  ),
                  Text(
                    subtitle,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    ),
    actions: [
      IconButton(
        icon: const Icon(Icons.hub_outlined),
        tooltip: context.l10n.mobile_agents_agent_hub_screen_agent_hub,
        onPressed: onHub,
      ),
      if (onTerminal != null)
        IconButton(
          icon: const Icon(Icons.terminal),
          tooltip: context.l10n.mobile_app_terminal,
          onPressed: onTerminal,
        ),
    ],
  );
}

String _firstPrompt(AgentHistory history) {
  for (final i in history.items) {
    if (i is UserItem) return i.text;
  }
  return '';
}
