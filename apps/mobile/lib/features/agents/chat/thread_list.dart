import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/chat_reader.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/chat/thread_blocks.dart';

/// The timeline of a chat: newest at the bottom, pull to refresh, swipe to the next
/// agent and a button to the end when the reader is away from it and news came in.
class ThreadList extends StatelessWidget {
  const ThreadList({
    super.key,
    required this.reader,
    required this.view,
    required this.empty,
    required this.blockAt,
    required this.onRefresh,
    required this.onSwipe,
    this.header,
    this.onLoadOlder,
    this.fromTop = true,
  });

  final ChatReader<ChatThread> reader;

  /// The thread as the reader left it (see [ChatReader.view]).
  final ChatThread view;

  /// Loaded and nothing to show.
  final bool empty;

  /// The widget of block `i` of [view] (0 = the oldest).
  final Widget Function(int i) blockAt;
  final Future<void> Function() onRefresh;
  final void Function(double velocity) onSwipe;

  /// A thread shorter than the room starts under the header (else it sits at the end).
  final bool fromTop;

  /// Above the oldest block.
  final Widget? header;

  /// Reads the older messages; null when the computer cannot send them.
  final VoidCallback? onLoadOlder;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final count = view.blocks.length;
    final cut = view.truncated || onLoadOlder != null;
    // Top to bottom: the header, the note about older messages, the blocks.
    final slots = count + (cut ? 1 : 0) + (header == null ? 0 : 1);
    return Stack(
      children: [
        RefreshIndicator(
          color: c.accent,
          onRefresh: onRefresh,
          child: GestureDetector(
            behavior: HitTestBehavior.translucent,
            onHorizontalDragEnd: (d) => onSwipe(d.primaryVelocity ?? 0),
            // A short thread starts under the header; the list is only as tall as its content (and as
            // lazy as ever: it never grows past the room), and a long one stays at its end.
            child: Align(
              alignment: fromTop ? Alignment.topCenter : Alignment.bottomCenter,
              child: ListView.builder(
                shrinkWrap: true,
                controller: reader.scroll,
                // Newest at the bottom, scrolled there on open.
                reverse: true,
                physics: const AlwaysScrollableScrollPhysics(),
                padding: const EdgeInsets.all(Space.lg),
                // Only the blocks near the viewport are built: a 200-item chat
                // costs what it shows.
                itemCount: slots,
                itemBuilder: (context, i) {
                  if (i < count) return blockAt(count - 1 - i);
                  if (!cut || i > count) return header!;
                  return Padding(
                    padding: const EdgeInsets.only(top: Space.md),
                    child: Center(
                      child: onLoadOlder != null
                          ? TextButton(
                              onPressed: onLoadOlder,
                              child: Text(context.l10n.mobile_agents_tab_older),
                            )
                          : Text(
                              context
                                  .l10n
                                  .mobile_agents_chat_thread_list_older_messages_not_shown,
                              style: Theme.of(context).textTheme.labelSmall!
                                  .copyWith(color: c.muted),
                            ),
                    ),
                  );
                },
              ),
            ),
          ),
        ),
        if (empty)
          EmptyState(
            title: context.l10n.mobile_agents_chat_thread_list_nothing_here_yet,
            message: context
                .l10n
                .mobile_agents_chat_thread_list_what_agent_does_shows,
          ),
        if (reader.hasNew)
          Positioned(
            bottom: Space.md,
            left: 0,
            right: 0,
            child: Center(
              child: NewActivityButton(onPressed: reader.jumpToEnd),
            ),
          ),
      ],
    );
  }
}
