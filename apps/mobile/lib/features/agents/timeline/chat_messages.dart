import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/markdown/atlas_markdown.dart';
import 'package:atlas_mobile/features/agents/timeline/copy_text.dart';

/// The colour of the agent a thread is with.
class ChatTint extends InheritedWidget {
  const ChatTint({super.key, required this.color, required super.child});
  final Color color;

  static Color? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<ChatTint>()?.color;

  @override
  bool updateShouldNotify(ChatTint old) => old.color != color;
}

/// What the user said: a bubble on the right, in the agent's colour.
class UserBubble extends StatelessWidget {
  const UserBubble(this.text, {super.key});
  final String text;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    const r = Radius.circular(18);
    return Align(
      alignment: Alignment.centerRight,
      child: GestureDetector(
        onLongPress: () => copyText(context, text),
        child: Container(
          constraints: BoxConstraints(
            maxWidth: MediaQuery.sizeOf(context).width * 0.82,
          ),
          padding: const EdgeInsets.symmetric(
            horizontal: Space.md,
            vertical: Space.md,
          ),
          decoration: BoxDecoration(
            color: (ChatTint.of(context) ?? c.accent).withValues(alpha: .24),
            borderRadius: const BorderRadius.only(
              topLeft: r,
              topRight: r,
              bottomLeft: r,
              bottomRight: Radius.circular(4),
            ),
          ),
          child: Text(text, style: TextStyle(color: c.text, height: 1.4)),
        ),
      ),
    );
  }
}

/// What another agent wrote to this one: its name over its words, never in the person's bubble.
class AgentWords extends StatelessWidget {
  const AgentWords(this.from, this.text, {super.key});
  final String from;
  final String text;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Container(
      padding: const EdgeInsets.all(Space.md),
      decoration: BoxDecoration(
        color: c.raised,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: c.border),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            from,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
          AssistantText(text),
        ],
      ),
    );
  }
}

/// What the agent said: Markdown on a quiet surface, the width of the thread.
class AssistantText extends StatelessWidget {
  const AssistantText(this.text, {super.key});
  final String text;

  @override
  Widget build(BuildContext context) => GestureDetector(
    behavior: HitTestBehavior.translucent,
    onLongPress: () => copyText(context, text),
    child: Container(
      width: double.infinity,
      padding: const EdgeInsets.all(Space.md),
      decoration: BoxDecoration(
        color: AtlasColors.of(context).raised,
        borderRadius: BorderRadius.circular(18),
      ),
      child: AtlasMarkdown(text),
    ),
  );
}

/// The agent's reasoning: one muted line, expands to the text.
class ThinkingRow extends StatefulWidget {
  const ThinkingRow(this.text, {super.key});
  final String text;

  @override
  State<ThinkingRow> createState() => _ThinkingRowState();
}

class _ThinkingRowState extends State<ThinkingRow> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          borderRadius: BorderRadius.circular(Space.radiusSm),
          onTap: () => setState(() => _open = !_open),
          onLongPress: () => copyText(context, widget.text),
          // The label is small; the touch area is not.
          child: MinTapTarget(
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.psychology_outlined, size: 16, color: c.faint),
                const SizedBox(width: Space.sm),
                Text(
                  context.l10n.mobile_agents_timeline_chat_messages_thought,
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted, fontStyle: FontStyle.italic),
                ),
                Icon(
                  _open ? Icons.expand_less : Icons.expand_more,
                  size: 16,
                  color: c.faint,
                ),
              ],
            ),
          ),
        ),
        if (_open)
          Container(
            margin: const EdgeInsets.only(
              left: Space.sm,
              top: 2,
              bottom: Space.xs,
            ),
            padding: const EdgeInsets.only(left: Space.md),
            decoration: BoxDecoration(
              border: Border(left: BorderSide(color: c.border, width: 2)),
            ),
            child: Text(
              widget.text,
              style: Theme.of(context).textTheme.bodyMedium!
                  .copyWith(color: c.muted, height: 1.45),
            ),
          ),
      ],
    );
  }
}

/// A chat nothing was said in yet: one question and one line of help, over the box.
class ChatEmpty extends StatelessWidget {
  const ChatEmpty({super.key});

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final theme = Theme.of(context).textTheme;
    return Align(
      alignment: Alignment.bottomLeft,
      child: SingleChildScrollView(
        reverse: true,
        padding: const EdgeInsets.all(Space.xl),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              context.l10n.mobile_chat_empty_question,
              style: theme.headlineSmall,
            ),
            const SizedBox(height: Space.sm),
            Text(
              context.l10n.mobile_chat_empty_help,
              style: theme.bodyMedium!.copyWith(color: c.muted),
            ),
          ],
        ),
      ),
    );
  }
}
