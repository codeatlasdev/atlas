/// What waits above the composer of a chat of the computer: cards to answer and the messages in its queue.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/chat_wire.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';

/// A call the engine holds until the person says yes or no. [canApprove] false: this phone may only look.
class ChatApprovalCard extends StatelessWidget {
  const ChatApprovalCard({
    super.key,
    required this.ask,
    required this.canApprove,
    required this.onAnswer,
  });
  final ChatAsk ask;
  final bool canApprove;
  final void Function(bool allow, {bool always}) onAnswer;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall!;
    final input = ask.input;
    final detail =
        input?['command'] ?? input?['file_path'] ?? input?['path'] ?? ask.title;
    return AttentionCard(
      strength: AttentionStrength.loud,
      radius: BorderRadius.circular(Space.radius),
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            ask.tool.isEmpty
                ? l.mobile_crew_approval_wants_to_run_unknown
                : l.mobile_crew_approval_wants_to_run(ask.tool),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontWeight: FontWeight.w600),
          ),
          if (detail != null) ...[
            const SizedBox(height: Space.sm),
            ApprovalScrollBox(
              maxHeight: 96,
              child: SelectableText(
                '$detail',
                style: small.copyWith(
                  fontFamily: monoFamily,
                  fontFamilyFallback: monoFallback,
                ),
              ),
            ),
          ],
          if (ask.always && canApprove && ask.rules.isNotEmpty) ...[
            const SizedBox(height: Space.xs),
            Text(
              l.mobile_chat_ask_always_rules(ask.rules.join(', ')),
              style: small.copyWith(color: c.muted),
            ),
          ],
          const SizedBox(height: Space.sm),
          if (!canApprove)
            Text(
              l.mobile_chat_ask_no_approve,
              style: small.copyWith(color: c.muted),
            )
          else
            Wrap(
              alignment: WrapAlignment.end,
              spacing: Space.sm,
              runSpacing: Space.sm,
              children: [
                OutlinedButton(
                  onPressed: () => onAnswer(false),
                  child: Text(l.mobile_crew_approval_deny),
                ),
                if (ask.always)
                  OutlinedButton(
                    onPressed: () => onAnswer(true, always: true),
                    child: Text(l.mobile_chat_ask_allow_session),
                  ),
                FilledButton(
                  onPressed: () => onAnswer(true),
                  child: Text(l.mobile_crew_delegation_allow),
                ),
              ],
            ),
        ],
      ),
    );
  }
}

/// The engine's questions: choose, or write.
class ChatQuestionCard extends StatefulWidget {
  const ChatQuestionCard({
    super.key,
    required this.ask,
    required this.enabled,
    required this.onAnswer,
    required this.onCancel,
  });
  final ChatAsk ask;
  final bool enabled;
  final void Function(Map<String, Object?> answers) onAnswer;
  final VoidCallback onCancel;

  @override
  State<ChatQuestionCard> createState() => _ChatQuestionCardState();
}

class _ChatQuestionCardState extends State<ChatQuestionCard> {
  final _chosen = <String, Set<String>>{};
  final _written = <String, TextEditingController>{};

  @override
  void dispose() {
    for (final c in _written.values) {
      c.dispose();
    }
    super.dispose();
  }

  Object? _answer(AskQuestion q) {
    final text = _written[q.id]?.text.trim() ?? '';
    if (text.isNotEmpty) return text;
    final chosen = _chosen[q.id];
    if (chosen == null || chosen.isEmpty) return null;
    return q.multi ? chosen.toList() : chosen.first;
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall!;
    final complete = widget.ask.questions.every((q) => _answer(q) != null);
    return AttentionCard(
      strength: AttentionStrength.loud,
      radius: BorderRadius.circular(Space.radius),
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final q in widget.ask.questions) ...[
            Text(
              q.question,
              style: const TextStyle(fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: Space.xs),
            for (final (value, label, detail) in q.options)
              // The card paints its own ground: the row needs a surface of its own for its touch feedback.
              Material(
                type: MaterialType.transparency,
                child: CheckboxListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  controlAffinity: ListTileControlAffinity.leading,
                  value: _chosen[q.id]?.contains(value) ?? false,
                  title: Text(label),
                  subtitle: detail == null
                      ? null
                      : Text(detail, style: small.copyWith(color: c.muted)),
                  onChanged: !widget.enabled
                      ? null
                      : (on) => setState(() {
                          final set = _chosen.putIfAbsent(q.id, () => {});
                          if (!q.multi) set.clear();
                          on == true ? set.add(value) : set.remove(value);
                          _written[q.id]?.clear();
                        }),
                ),
              ),
            TextField(
              controller: _written.putIfAbsent(q.id, TextEditingController.new),
              enabled: widget.enabled,
              obscureText: q.secret,
              decoration: InputDecoration(hintText: l.mobile_chat_ask_write),
              onChanged: (_) => setState(() => _chosen.remove(q.id)),
            ),
            const SizedBox(height: Space.sm),
          ],
          if (!widget.enabled)
            Text(l.mobile_chat_view_only, style: small.copyWith(color: c.muted))
          else
            Wrap(
              alignment: WrapAlignment.end,
              spacing: Space.sm,
              children: [
                TextButton(
                  onPressed: widget.onCancel,
                  child: Text(l.mobile_chat_ask_dismiss),
                ),
                FilledButton(
                  onPressed: complete
                      ? () => widget.onAnswer({
                          for (final q in widget.ask.questions)
                            q.id: _answer(q),
                        })
                      : null,
                  child: Text(l.mobile_inbox_attention_cards_answer),
                ),
              ],
            ),
        ],
      ),
    );
  }
}

/// One message waiting its turn: where it stands, and what can still be done to it.
class QueueCard extends StatelessWidget {
  const QueueCard({
    super.key,
    required this.message,
    required this.position,
    required this.count,
    this.onNow,
    this.onEdit,
    this.onRemove,
  });
  final QueuedMessage message;
  final int position;
  final int count;
  final VoidCallback? onNow;
  final VoidCallback? onEdit;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall!;
    return Container(
      key: ValueKey('queued-${message.clientId}'),
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 6),
      padding: const EdgeInsets.fromLTRB(Space.md, Space.sm, Space.xs, 0),
      decoration: BoxDecoration(
        color: c.base,
        borderRadius: BorderRadius.circular(Space.radius),
        border: Border.all(color: c.borderSubtle),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(message.text, maxLines: 2, overflow: TextOverflow.ellipsis),
          Row(
            children: [
              Expanded(
                child: Text(
                  message.going
                      ? l.mobile_chat_queue_next_step
                      : l.mobile_chat_queue_waiting(position, count),
                  style: small.copyWith(color: c.muted),
                ),
              ),
              if (onNow != null && !message.going)
                IconButton(
                  tooltip: l.mobile_chat_queue_send_now,
                  onPressed: onNow,
                  icon: const Icon(Icons.bolt_rounded, size: 18),
                ),
              if (onEdit != null && !message.going)
                IconButton(
                  tooltip: l.common_action_edit,
                  onPressed: onEdit,
                  icon: const Icon(Icons.edit_outlined, size: 18),
                ),
              if (onRemove != null && !message.going)
                IconButton(
                  tooltip: l.common_action_delete,
                  onPressed: onRemove,
                  icon: const Icon(Icons.close_rounded, size: 18),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
