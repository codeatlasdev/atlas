import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/chat/capped_strips.dart';
import 'package:atlas_mobile/features/agents/helpers_line.dart';
import 'package:atlas_mobile/features/agents/hub/agent_detail.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/tree/now_strip.dart';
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
    required this.status,
    required this.onFocus,
    required this.onHub,
    this.onMessage,
    this.notice,
  });

  /// The line about how old the screen is, when there is one. First, and inside the cap with the rest.
  final Widget? notice;

  final double bodyHeight;

  /// The crew; the detail sheet listens to it, so it stays live while open.
  final ValueNotifier<AgentTree> treeNotifier;

  /// The agent the timeline shows (`''` = the main one).
  final String focus;
  final AgentStatus status;
  final void Function(String id) onFocus;
  final VoidCallback onHub;

  /// Starts a message about that agent; null hides the button.
  final void Function(AgentNode node)? onMessage;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final tree = treeNotifier.value;
    final focusNode = tree.node(focus);
    final act = focus.isEmpty
        ? mainAct(l, status, tree)
        : focusNode == null
        ? NowAct(l.common_state_loading, NowTone.quiet)
        : subAct(l, focusNode);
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
        NowStrip(
          act: act,
          // The totals are one step away: the detail of this agent.
          onTap: focusNode == null
              ? null
              : () => showAgentDetail(
                  context,
                  tree: treeNotifier,
                  id: focusNode.id,
                  fallbackAgent: status.agent,
                  onOpen: onFocus,
                  onJump: onFocus,
                  onMessage: onMessage,
                ),
        ),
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
