import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/floating_tab_bar.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/inbox/activity_row.dart';
import 'package:atlas_mobile/features/inbox/attention_cards.dart';
export 'package:atlas_mobile/features/inbox/inbox_providers.dart';
import 'package:atlas_mobile/features/inbox/inbox_providers.dart';

/// Inbox tab: everything that needs you, on every paired computer.
class InboxScreen extends ConsumerStatefulWidget {
  const InboxScreen({super.key});

  @override
  ConsumerState<InboxScreen> createState() => _InboxScreenState();
}

class _InboxScreenState extends ConsumerState<InboxScreen> {
  /// The "seen" mark as it was when the screen opened: unread dots stay put while you
  /// read, and clear on the next visit.
  DateTime? _seenBefore;

  @override
  void initState() {
    super.initState();
    _seenBefore = ref.read(inboxSeenProvider);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) ref.read(inboxSeenProvider.notifier).markSeen();
    });
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final items = ref.watch(inboxProvider);
    final recent = ref.watch(recentActivityProvider);
    final knowledge = inboxKnowledge(ref);
    void open(Attention a) => openAttention(context, a);
    // Nothing to list AND not everything answered: a spinner or the reason, never "All clear".
    if (items.isEmpty && recent.isEmpty && knowledge.unknown != null) {
      return Scaffold(
        body: SafeArea(
          bottom: false,
          child: Padding(
            padding: const EdgeInsets.only(bottom: kFloatingBarScrollPad),
            child: AsyncView<void>(
              value: knowledge.unknown == InboxUnknown.loading
                  ? const AsyncLoading<void>()
                  : AsyncError<void>(knowledge.error!, StackTrace.empty),
              data: (_) => const SizedBox.shrink(),
              errorTitle: context.l10n.mobile_inbox_couldn_t_read_inbox,
              onRetry: () {
                ref.invalidate(crewDevicesProvider);
                for (final d
                    in ref.read(crewDevicesProvider).value ??
                        const <MacDevice>[]) {
                  ref.invalidate(crewProvider(d));
                }
              },
            ),
          ),
        ),
      );
    }
    if (items.isEmpty && recent.isEmpty) {
      return Scaffold(
        body: SafeArea(
          bottom: false,
          child: Padding(
            padding: const EdgeInsets.only(bottom: kFloatingBarScrollPad),
            child: EmptyState(
              icon: Icon(
                Icons.notifications_none_rounded,
                size: 56,
                color: c.faint,
              ),
              title: context.l10n.mobile_home_dashboard_all_clear,
              message: context.l10n.mobile_inbox_what_crew_agents_finish,
            ),
          ),
        ),
      );
    }
    return Scaffold(
      body: SafeArea(
        bottom: false,
        child: ListView(
          padding: const EdgeInsets.only(
            bottom: Space.xxl + kFloatingBarScrollPad,
          ),
          children: [
            TabTitle(context.l10n.mobile_ui_floating_tab_bar_inbox),
            if (items.isNotEmpty) ...[
              // The section header brings its own space above; the title line already ends with one.
              Padding(
                padding: EdgeInsets.symmetric(horizontal: Space.lg),
                child: SectionHeader(context.l10n.mobile_crew_run_needs_you),
              ),
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: Space.lg),
                child: Column(
                  children: [
                    AttentionHero(item: items.first, onOpen: open),
                    for (var i = 1; i < items.length; i++)
                      AttentionMore(item: items[i], onOpen: open),
                  ],
                ),
              ),
            ],
            if (recent.isNotEmpty) ...[
              Padding(
                padding: EdgeInsets.fromLTRB(Space.lg, Space.lg, Space.lg, 0),
                child: SectionHeader(context.l10n.mobile_inbox_recent),
              ),
              for (var i = 0; i < recent.length; i++)
                ActivityRow(
                  item: recent[i],
                  unread:
                      _seenBefore == null || recent[i].at.isAfter(_seenBefore!),
                  last: i == recent.length - 1,
                ),
            ],
          ],
        ),
      ),
    );
  }
}
