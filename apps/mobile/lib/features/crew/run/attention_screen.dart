/// What needs a person, across every crewmate (N2): calls held for an answer, questions, parked cards, budget stops
/// and failed tasks, oldest first, each with how long it has waited and what answering means. Tapping an entry
/// opens its crewmate's chat at the task, where the answer is given. An entry clears when answered (hostd pushes it).
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/run/attention_text.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';

class AttentionScreen extends ConsumerWidget {
  const AttentionScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l10n = context.l10n;
    final all = ref.watch(crewAttentionAllProvider);
    return Scaffold(
      appBar: AppBar(title: Text(l10n.mobile_crew_run_needs_you)),
      body: AttentionList(
        all: all,
        onRetry: () => ref.invalidate(crewAttentionProvider),
        onOpen: (item) => context.push(
          '/crew/${item.device.nodeId}/${item.entry.crewmateId}',
          extra: {'device': item.device, 'scrollToTaskId': item.entry.taskId},
        ),
      ),
    );
  }
}

/// The list and its states: loading, error (with a retry), empty (with what shows up here), the entries.
class AttentionList extends StatelessWidget {
  const AttentionList({
    super.key,
    required this.all,
    required this.onRetry,
    required this.onOpen,
  });

  final ({List<AttentionItem> items, bool loading, Object? error}) all;
  final VoidCallback onRetry;
  final void Function(AttentionItem) onOpen;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final items = all.items;
    if (items.isEmpty) {
      if (all.error != null) {
        return EmptyState(
          title: l10n.mobile_crew_run_attention_error,
          message: '${all.error}',
          action: FilledButton(
            onPressed: onRetry,
            child: Text(l10n.mobile_crew_run_retry),
          ),
        );
      }
      if (all.loading) {
        return Center(
          child: Semantics(
            label: l10n.mobile_crew_run_loading,
            child: const CircularProgressIndicator(),
          ),
        );
      }
      return EmptyState(
        title: l10n.mobile_crew_run_attention_empty,
        message: l10n.mobile_crew_run_attention_empty_hint,
      );
    }
    return ListView.separated(
      padding: const EdgeInsets.all(Space.md),
      itemCount: items.length,
      separatorBuilder: (_, _) => const SizedBox(height: Space.sm),
      itemBuilder: (_, i) =>
          AttentionTile(item: items[i], onTap: () => onOpen(items[i])),
    );
  }
}

class AttentionTile extends StatelessWidget {
  const AttentionTile({super.key, required this.item, required this.onTap});

  final AttentionItem item;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    final t = Theme.of(context).textTheme;
    final e = item.entry;
    final waiting = l10n.mobile_crew_run_attention_waiting(
      attentionAge(e.age(item.readAt, DateTime.now())),
    );
    final what = attentionTitle(l10n, e);
    final means = answerMeaning(l10n, e);
    return Semantics(
      container: true,
      button: true,
      label:
          '${e.crewmateName}: $what${means == null ? '' : ', $means'}, $waiting',
      onTap: onTap,
      child: ExcludeSemantics(
        child: Material(
          color: c.raised,
          borderRadius: BorderRadius.circular(Space.radius),
          child: InkWell(
            borderRadius: BorderRadius.circular(Space.radius),
            onTap: onTap,
            child: Padding(
              padding: const EdgeInsets.all(Space.md),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          e.crewmateName,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: t.titleSmall!.copyWith(
                            color: c.text,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                      Text(
                        waiting,
                        style: t.bodySmall!.copyWith(color: c.muted),
                      ),
                      Icon(
                        Icons.chevron_right_rounded,
                        size: 18,
                        color: c.muted,
                      ),
                    ],
                  ),
                  const SizedBox(height: 2),
                  Text(
                    what,
                    style: t.bodyMedium!.copyWith(
                      color: e.kind == AttentionKind.failed ? c.error : c.text,
                    ),
                  ),
                  if (means != null)
                    Text(means, style: t.bodySmall!.copyWith(color: c.muted)),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
