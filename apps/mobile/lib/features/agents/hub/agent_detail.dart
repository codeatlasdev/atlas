import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/hub/context_bar.dart';
import 'package:atlas_mobile/features/agents/hub/hub_row.dart';
import 'package:atlas_mobile/features/agents/tree/node_ring.dart';

/// The agent's detail as a sheet: Task, Current, Usage (with the context bar), Lineage
/// (tap to jump), Recent activity, and the ways to talk to it.
///
/// [tree] is read live; [id] picks the node. [onOpen] opens its conversation, [onJump]
/// shows another node's detail (lineage), [onMessage] (when given) starts a message
/// to/about it.
Future<void> showAgentDetail(
  BuildContext context, {
  required ValueNotifier<AgentTree> tree,
  required String id,
  required String fallbackAgent,
  required void Function(String id) onOpen,
  required void Function(String id) onJump,
  void Function(AgentNode node)? onMessage,
}) => showModalBottomSheet<void>(
  context: context,
  showDragHandle: true,
  isScrollControlled: true,
  backgroundColor: AtlasColors.of(context).overlay,
  builder: (ctx) => ValueListenableBuilder<AgentTree>(
    valueListenable: tree,
    builder: (ctx, t, _) {
      final node = t.node(id);
      if (node == null) {
        return SafeArea(
          child: Padding(
            padding: EdgeInsets.all(Space.xl),
            child: Text(context.l10n.mobile_agents_hub_agent_detail_agent_gone),
          ),
        );
      }
      return AgentDetail(
        node: node,
        tree: t,
        fallbackAgent: fallbackAgent,
        onOpen: (x) {
          Navigator.pop(ctx);
          onOpen(x);
        },
        onJump: (x) {
          Navigator.pop(ctx);
          onJump(x);
        },
        onMessage: onMessage == null
            ? null
            : (m) {
                Navigator.pop(ctx);
                onMessage(m);
              },
      );
    },
  ),
);

/// The body of [showAgentDetail].
class AgentDetail extends StatelessWidget {
  const AgentDetail({
    super.key,
    required this.node,
    required this.tree,
    required this.fallbackAgent,
    required this.onOpen,
    required this.onJump,
    this.onMessage,
  });

  final AgentNode node;
  final AgentTree tree;
  final String fallbackAgent;
  final void Function(String id) onOpen;
  final void Function(String id) onJump;
  final void Function(AgentNode node)? onMessage;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final n = node;
    final theme = Theme.of(context).textTheme;
    final parent = n.isRoot ? null : tree.node(n.parent ?? '');
    final kids = tree.children(n.id);
    final task = hubTask(n);
    final share = n.contextShare;

    Widget section(String title, Widget child) => Padding(
      padding: const EdgeInsets.only(top: Space.lg),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(title, style: theme.titleSmall),
          const SizedBox(height: Space.xs),
          child,
        ],
      ),
    );

    // The content scrolls; the ways to act on the agent stay pinned under it.
    return SafeArea(
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.sizeOf(context).height * .88,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Flexible(
              child: SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, 0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Row(
                      children: [
                        NodeRing(node: n, fallbackAgent: fallbackAgent),
                        const SizedBox(width: Space.md),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                n.isRoot
                                    ? context.l10n.mobile_app_main_2
                                    : n.id,
                                style: theme.titleMedium,
                              ),
                              Text(
                                [
                                  nodeStatusLabel(context.l10n, n),
                                  hubMeta(n, fallbackAgent),
                                ].where((s) => s.isNotEmpty).join(' · '),
                                style: Theme.of(context).textTheme.bodySmall!
                                    .copyWith(color: c.muted),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                    if (task.isNotEmpty)
                      section(
                        context.l10n.mobile_agents_hub_agent_detail_task,
                        // The root's is a title; an assignment is markdown.
                        n.isRoot
                            ? SelectableText(
                                task,
                                style: TextStyle(color: c.text, height: 1.4),
                              )
                            : AtlasMarkdown(n.task ?? ''),
                      ),
                    if (n.running && (n.now ?? '').isNotEmpty)
                      section(
                        context.l10n.mobile_agents_hub_agent_detail_current,
                        Row(
                          children: [
                            StatusDot(color: c.accent, pulse: true, size: 7),
                            const SizedBox(width: Space.sm),
                            Expanded(
                              child: Text(
                                n.now!,
                                style: TextStyle(color: c.text, height: 1.4),
                              ),
                            ),
                          ],
                        ),
                      ),
                    section(
                      context.l10n.mobile_app_usage,
                      Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            [
                                  costText(n.cost),
                                  if (n.activeMs > 0)
                                    context.l10n
                                        .mobile_agents_hub_agent_detail_active(
                                          durationText(n.activeMs),
                                        ),
                                  if (n.requests > 0)
                                    context.l10n
                                        .mobile_agents_hub_agent_detail_req(
                                          n.requests,
                                        ),
                                  if (n.toolCount > 0)
                                    context.l10n
                                        .mobile_agents_hub_agent_detail_tools(
                                          n.toolCount,
                                        ),
                                  if (n.tokens > 0)
                                    context.l10n
                                        .mobile_agents_hub_agent_detail_tok(
                                          tokensText(n.tokens),
                                        ),
                                ]
                                .where((s) => s.isNotEmpty)
                                .join(' · ')
                                .ifEmpty('—'),
                            key: const ValueKey('detail-usage'),
                            style: TextStyle(color: c.muted, height: 1.4),
                          ),
                          if (share != null) ...[
                            const SizedBox(height: Space.sm),
                            ContextBar(
                              tokens: n.contextTokens!,
                              window: n.contextWindow!,
                            ),
                          ],
                        ],
                      ),
                    ),
                    if (parent != null || kids.isNotEmpty)
                      section(
                        context.l10n.mobile_agents_hub_agent_detail_lineage,
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            if (parent != null)
                              _LineageLink(
                                key: const ValueKey('lineage-parent'),
                                prefix: context
                                    .l10n
                                    .mobile_agents_hub_agent_detail_spawned_by,
                                label: parent.isRoot
                                    ? parent.name?.trim().isNotEmpty == true
                                          ? parent.name!.trim()
                                          : context.l10n.mobile_app_main_2
                                    : parent.id,
                                onTap: () => onJump(parent.id),
                              ),
                            if (kids.isNotEmpty)
                              Padding(
                                padding: const EdgeInsets.only(top: 2),
                                child: Text(
                                  context.l10n
                                      .mobile_agents_hub_agent_detail_children(
                                        kids.length,
                                      ),
                                  style: Theme.of(context).textTheme.bodySmall!
                                      .copyWith(color: c.muted),
                                ),
                              ),
                            for (final k in kids)
                              _LineageLink(
                                key: ValueKey('lineage-child-${k.id}'),
                                prefix: '↳',
                                label: k.id,
                                onTap: () => onJump(k.id),
                              ),
                          ],
                        ),
                      ),
                    if (n.todos != null && n.todos!.total > 0)
                      section(
                        context.l10n.mobile_agents_hub_agent_detail_todos,
                        Text(
                          context.l10n
                                  .mobile_agents_hub_agent_detail_todos_done(
                                    n.todos!.done,
                                    n.todos!.total,
                                  ) +
                              (n.todos!.current == null
                                  ? ''
                                  : ' · ${n.todos!.current!.content}'),
                          style: TextStyle(color: c.muted, height: 1.4),
                        ),
                      ),
                    if (n.recent.isNotEmpty)
                      section(
                        context
                            .l10n
                            .mobile_agents_hub_agent_detail_recent_activity,
                        Column(
                          key: const ValueKey('detail-recent'),
                          children: [
                            for (final r in n.recent.reversed) _RecentRow(r),
                          ],
                        ),
                      ),
                    if ((n.report ?? '').isNotEmpty)
                      section(
                        context.l10n.mobile_agents_hub_agent_detail_report,
                        SelectableText(n.report!),
                      ),
                    const SizedBox(height: Space.md),
                  ],
                ),
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(
                maxHeight: MediaQuery.sizeOf(context).height * .3,
              ),
              child: SingleChildScrollView(
                child: Container(
                  width: double.infinity,
                  decoration: BoxDecoration(
                    border: Border(top: BorderSide(color: c.borderSubtle)),
                  ),
                  padding: const EdgeInsets.fromLTRB(
                    Space.lg,
                    Space.md,
                    Space.lg,
                    Space.md,
                  ),
                  child: Wrap(
                    spacing: Space.sm,
                    runSpacing: Space.sm,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      // One main action; the parent is a tap away in Hierarchy above.
                      FilledButton(
                        key: const ValueKey('detail-open'),
                        onPressed: () => onOpen(n.id),
                        child: Text(
                          context
                              .l10n
                              .mobile_agents_hub_agent_detail_open_conversation,
                        ),
                      ),
                      if (onMessage != null)
                        TextButton(
                          key: const ValueKey('detail-message'),
                          onPressed: () => onMessage!(n),
                          child: Text(
                            n.isRoot
                                ? context.l10n.mobile_crew_chat_composer_hint
                                : context.l10n
                                      .mobile_agents_hub_agent_detail_message_main_about(
                                        n.label,
                                      ),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

extension on String {
  String ifEmpty(String other) => isEmpty ? other : this;
}

class _LineageLink extends StatelessWidget {
  const _LineageLink({
    super.key,
    required this.prefix,
    required this.label,
    required this.onTap,
  });
  final String prefix;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return InkWell(
      onTap: onTap,
      child: MinTapTarget(
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              prefix,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
            const SizedBox(width: Space.sm),
            Flexible(
              child: Text(
                label,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(fontWeight: FontWeight.w600, color: c.accent),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _RecentRow extends StatelessWidget {
  const _RecentRow(this.call);
  final RecentCall call;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final (icon, color) = switch (call.status) {
      'ok' => (Icons.check_rounded, c.success),
      'error' => (Icons.close_rounded, c.error),
      _ => (Icons.autorenew_rounded, c.accent),
    };
    final at = agoText(context.l10n, call.at);
    final small = Theme.of(context).textTheme.bodySmall!;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(icon, size: 14, color: color),
          const SizedBox(width: Space.sm),
          Expanded(
            child: Text.rich(
              TextSpan(
                children: [
                  TextSpan(
                    text: call.tool,
                    style: TextStyle(
                      fontWeight: FontWeight.w600,
                      color: c.text,
                    ),
                  ),
                  if (call.intent.isNotEmpty && call.intent != call.tool)
                    TextSpan(
                      text: '  ${call.intent}',
                      style: TextStyle(color: c.muted),
                    ),
                ],
              ),
              style: small.copyWith(color: c.text, height: 1.3),
            ),
          ),
          if (at.isNotEmpty) ...[
            const SizedBox(width: Space.sm),
            // One line, whatever the text size: a time cut in two reads as two numbers.
            Text(
              at,
              maxLines: 1,
              softWrap: false,
              style: small.copyWith(color: c.muted),
            ),
          ],
        ],
      ),
    );
  }
}
