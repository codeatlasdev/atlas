import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/agents/chat/capped_strips.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/tree/strip_decoration.dart';
import 'package:atlas_mobile/features/agents/tree/todo_card.dart';

/// Above the timeline, each fact once: what the focused agent is doing now, its subagents as counts
/// (a tap opens the hub) and, on the main agent, its plan. On a short phone, with large text or the
/// keyboard up, they scroll inside a capped area and the timeline keeps the rest.
class ChatStrips extends StatelessWidget {
  const ChatStrips({
    super.key,
    required this.bodyHeight,
    required this.treeNotifier,
    required this.focus,
    required this.onHub,
    this.notice,
  });

  /// The line about how old the screen is, when there is one. First, and inside the cap with the rest.
  final Widget? notice;

  final double bodyHeight;

  /// The crew; the detail sheet listens to it, so it stays live while open.
  final ValueNotifier<AgentTree> treeNotifier;

  /// The agent the timeline shows (`''` = the main one).
  final String focus;
  final VoidCallback onHub;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final tree = treeNotifier.value;
    final counts = HelperCounts(
      running: tree.running,
      waiting: tree.subs.where((n) => n.status == 'pending').length,
      done: tree.done,
      failed: tree.failed,
    );
    return CappedStrips(
      bodyHeight: bodyHeight,
      children: [
        ?notice,
        if (focus.isEmpty && !counts.isEmpty)
          InkWell(
            key: const ValueKey('helpers'),
            onTap: onHub,
            child: Container(
              width: double.infinity,
              constraints: const BoxConstraints(minHeight: 48),
              alignment: Alignment.centerLeft,
              decoration: stripDecoration(c),
              padding: const EdgeInsets.symmetric(
                horizontal: Space.lg,
                vertical: Space.sm,
              ),
              child: HelpersLine(counts),
            ),
          ),
        if (focus.isEmpty)
          if (tree.node('')?.todos case final todos? when todos.total > 0)
            TodoCard(todos),
      ],
    );
  }
}
