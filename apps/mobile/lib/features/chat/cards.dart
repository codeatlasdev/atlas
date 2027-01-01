/// What waits above the composer of a chat of the computer: cards to answer and the messages in its queue.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/features/chat/risk_lines.dart';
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
            approvalTitle(l, ask.tool, input),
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
          RiskLines(input),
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

/// What is chosen so far in each question of a card, by question id.
typedef Chosen = Map<String, Set<String>>;

/// The answers of [ask]: what is chosen, and [written] for every question nothing is chosen in. Null while one of
/// them has neither.
Map<String, Object?>? answersOf(ChatAsk ask, Chosen chosen, [String? written]) {
  final out = <String, Object?>{};
  for (final q in ask.questions) {
    final picked = chosen[q.id];
    if (picked != null && picked.isNotEmpty) {
      out[q.id] = q.multi ? picked.toList() : picked.first;
    } else if (written != null && written.isNotEmpty) {
      out[q.id] = written;
    } else {
      return null;
    }
  }
  return out;
}

/// The engine's questions. One question with one answer is answered by the press on it; written words are typed in
/// the message box under the card.
class ChatQuestionCard extends StatefulWidget {
  const ChatQuestionCard({
    super.key,
    required this.ask,
    required this.chosen,
    required this.enabled,
    required this.onAnswer,
    required this.onCancel,
  });
  final ChatAsk ask;

  /// Kept by the chat, so what is chosen here goes with what is written there.
  final Chosen chosen;
  final bool enabled;
  final void Function(Map<String, Object?> answers) onAnswer;
  final VoidCallback onCancel;

  @override
  State<ChatQuestionCard> createState() => _ChatQuestionCardState();
}

class _ChatQuestionCardState extends State<ChatQuestionCard> {
  /// Only for a secret: it must not be typed in the message box, which keeps what is in it.
  final _secret = <String, TextEditingController>{};

  @override
  void dispose() {
    for (final c in _secret.values) {
      c.dispose();
    }
    super.dispose();
  }

  /// A press answers by itself: nothing else is left to choose.
  bool get _direct =>
      widget.ask.questions.length == 1 && !widget.ask.questions.single.multi;

  void _pick(AskQuestion q, String value) {
    if (_direct) return widget.onAnswer({q.id: value});
    setState(() {
      final set = widget.chosen.putIfAbsent(q.id, () => {});
      if (!q.multi) {
        set
          ..clear()
          ..add(value);
      } else if (!set.remove(value)) {
        set.add(value);
      }
    });
  }

  Map<String, Object?>? _answers() => answersOf(widget.ask, {
    ...widget.chosen,
    for (final e in _secret.entries)
      if (e.value.text.trim().isNotEmpty) e.key: {e.value.text.trim()},
  });

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    final small = Theme.of(context).textTheme.bodySmall!;
    final answers = _answers();
    return AttentionCard(
      strength: AttentionStrength.loud,
      radius: BorderRadius.circular(Space.radius),
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      padding: const EdgeInsets.symmetric(
        horizontal: Space.md,
        vertical: Space.sm,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final q in widget.ask.questions) ...[
            Text(
              q.question,
              style: const TextStyle(fontWeight: FontWeight.w600),
            ),
            for (final (value, label, detail) in q.options)
              _Option(
                label: label,
                detail: detail,
                several: q.multi,
                picked: widget.chosen[q.id]?.contains(value) ?? false,
                onTap: widget.enabled ? () => _pick(q, value) : null,
              ),
            if (q.secret)
              TextField(
                controller: _secret.putIfAbsent(
                  q.id,
                  TextEditingController.new,
                ),
                enabled: widget.enabled,
                obscureText: true,
                decoration: InputDecoration(hintText: l.mobile_chat_ask_write),
                onChanged: (_) => setState(() {}),
              ),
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
                if (!_direct || widget.ask.questions.single.secret)
                  FilledButton(
                    onPressed: answers == null
                        ? null
                        : () => widget.onAnswer(answers),
                    child: Text(l.mobile_inbox_attention_cards_answer),
                  ),
              ],
            ),
        ],
      ),
    );
  }
}

/// One choice: a radio row where only one is allowed, a box where several are.
class _Option extends StatelessWidget {
  const _Option({
    required this.label,
    required this.detail,
    required this.several,
    required this.picked,
    required this.onTap,
  });
  final String label;
  final String? detail;
  final bool several;
  final bool picked;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Semantics(
      button: true,
      checked: several ? picked : null,
      selected: several ? null : picked,
      inMutuallyExclusiveGroup: !several,
      child: InkWell(
        borderRadius: BorderRadius.circular(Space.radiusSm),
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 48),
          child: Row(
            children: [
              Icon(
                several
                    ? (picked
                          ? Icons.check_box_rounded
                          : Icons.check_box_outline_blank_rounded)
                    : (picked
                          ? Icons.radio_button_checked_rounded
                          : Icons.radio_button_unchecked_rounded),
                size: 20,
                color: picked ? c.accent : c.muted,
              ),
              const SizedBox(width: Space.md),
              Expanded(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(label),
                    if (detail != null)
                      Text(
                        detail!,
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
    this.status,
    this.onNow,
    this.onEdit,
    this.onRemove,
  });
  final QueuedMessage message;
  final int position;
  final int count;

  /// Why it waits, where that is more than its place in line.
  final String? status;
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
                  status ??
                      (message.going
                          ? l.mobile_chat_queue_next_step
                          : l.mobile_chat_queue_waiting(position, count)),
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
