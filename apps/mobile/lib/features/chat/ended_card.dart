import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/attention_card.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// An agent that left its terminal: said where the composer was, with the way on.
class EndedCard extends StatelessWidget {
  const EndedCard({super.key, required this.onNew, this.onResume});

  /// Null where the computer cannot go on with the session.
  final VoidCallback? onResume;
  final VoidCallback onNew;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    return AttentionCard(
      tone: AttentionTone.info,
      radius: BorderRadius.circular(Space.radius),
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            l.mobile_chat_ended_title,
            style: const TextStyle(fontWeight: FontWeight.w600),
          ),
          Text(
            l.mobile_chat_ended_message,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: AtlasColors.of(context).muted),
          ),
          const SizedBox(height: Space.sm),
          if (onResume != null)
            FilledButton(
              onPressed: onResume,
              child: Text(l.mobile_chat_ended_resume),
            ),
          TextButton(onPressed: onNew, child: Text(l.mobile_chat_ended_new)),
        ],
      ),
    );
  }
}
