import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/agent_tree.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/hub/hub_filter.dart';
import 'package:atlas_mobile/features/agents/hub/hub_totals.dart';
import 'package:atlas_mobile/features/agents/tree/strip_decoration.dart';

class HubHeader extends StatelessWidget {
  const HubHeader({
    super.key,
    required this.running,
    required this.parked,
    required this.totals,
    required this.layout,
    required this.onLayout,
    required this.filter,
    required this.onFilter,
    required this.tree,
  });

  final int running;
  final int parked;
  final HubTotals totals;
  final HubLayout layout;
  final void Function(HubLayout) onLayout;
  final HubFilter filter;
  final void Function(HubFilter) onFilter;
  final AgentTree tree;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    String label(HubFilter f) => switch (f) {
      HubFilter.all => context.l10n.mobile_agents_hub_hub_header_all(
        tree.nodes.length,
      ),
      HubFilter.running => context.l10n.mobile_agents_hub_hub_header_running(
        tree.nodes.where(f.admits).length,
      ),
      HubFilter.done => context.l10n.mobile_agents_hub_hub_header_done(
        tree.nodes.where((n) => n.done).length,
      ),
      HubFilter.failed => context.l10n.mobile_agents_hub_hub_header_failed(
        tree.nodes.where((n) => n.failed).length,
      ),
    };
    return Container(
      decoration: stripDecoration(c),
      padding: const EdgeInsets.fromLTRB(
        Space.lg,
        Space.sm,
        Space.lg,
        Space.md,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: Space.md,
            runSpacing: Space.sm,
            children: [
              Text(
                context.l10n.mobile_agents_hub_hub_header_running_parked(
                  running,
                  parked,
                ),
                key: const ValueKey('hub-counts'),
                style: Theme.of(context).textTheme.bodyLarge!
                    .copyWith(fontWeight: FontWeight.w700),
              ),
              SegmentedButton<HubLayout>(
                showSelectedIcon: false,
                style: const ButtonStyle(
                  tapTargetSize: MaterialTapTargetSize.padded,
                ),
                segments: [
                  ButtonSegment(
                    value: HubLayout.flat,
                    label: Text(context.l10n.mobile_agents_hub_hub_header_flat),
                  ),
                  ButtonSegment(
                    value: HubLayout.byParent,
                    label: Text(
                      context.l10n.mobile_agents_hub_hub_header_by_parent,
                    ),
                  ),
                ],
                selected: {layout},
                onSelectionChanged: (s) => onLayout(s.first),
              ),
            ],
          ),
          if (totals.line(context.l10n).isNotEmpty) ...[
            const SizedBox(height: Space.xs),
            Text(
              totals.line(context.l10n),
              key: const ValueKey('hub-totals'),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          ],
          const SizedBox(height: Space.sm),
          // Four chips share the width: none may hide off the edge of a phone.
          Row(
            children: [
              for (final f in HubFilter.values)
                Expanded(
                  child: Padding(
                    padding: EdgeInsets.only(
                      right: f == HubFilter.values.last ? 0 : Space.xs,
                    ),
                    child: ChoiceChip(
                      key: ValueKey('hub-filter-${f.name}'),
                      label: SizedBox(
                        width: double.infinity,
                        child: Text(
                          label(f),
                          textAlign: TextAlign.center,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      selected: filter == f,
                      showCheckmark: false,
                      labelPadding: EdgeInsets.zero,
                      padding: EdgeInsets.zero,
                      onSelected: (_) => onFilter(f),
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
