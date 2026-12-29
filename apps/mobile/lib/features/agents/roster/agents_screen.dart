import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/floating_tab_bar.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/skeleton.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/agents/roster/agent_row_tile.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/projects/projects_provider.dart';

/// The Agents tab: every agent of every paired computer, whatever its project. Who needs you first,
/// then who works, who is idle and who finished.
class AgentsScreen extends ConsumerStatefulWidget {
  const AgentsScreen({super.key});

  @override
  ConsumerState<AgentsScreen> createState() => _AgentsScreenState();
}

class _AgentsScreenState extends ConsumerState<AgentsScreen> {
  /// The filters: a computer's node id and a project's name; null is all.
  String? _computer;
  String? _project;

  Future<void> _refresh(List<MacDevice> devices) async {
    for (final d in devices) {
      // A computer that is away is dialled again; a connected one is asked again.
      if (ref.read(connectionNotifierProvider(d)).value == null) {
        ref.invalidate(connectionNotifierProvider(d));
      }
      ref.invalidate(projectListProvider(d));
      ref.invalidate(agentStatusMapNotifierProvider(d));
    }
    await Future.wait([
      for (final d in devices)
        ref.read(agentsOverviewProvider(d).notifier).refresh(),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final listed = ref.watch(crewDevicesProvider);
    final devices = [
      for (final d in listed.value ?? const <MacDevice>[])
        if (d.via == null) d,
    ];
    final computers = [
      for (final d in devices) ref.watch(computerAgentsProvider(d)),
    ];
    final projects = {
      for (final m in computers)
        for (final r in m.rows) ?r.project,
    }.toList()..sort();
    // A filter whose computer or project is gone says nothing: it is dropped.
    final computer = devices.any((d) => d.nodeId == _computer)
        ? _computer
        : null;
    final project = projects.contains(_project) ? _project : null;
    final shown = [
      for (final m in computers)
        if (computer == null || m.device.nodeId == computer) m,
    ];
    final away = {
      for (final m in shown)
        if (m.away) m.device.nodeId,
    };
    final rows = [
      for (final m in shown)
        for (final r in m.rows)
          if (project == null || r.project == project) r,
    ]..sort(compareRows);
    final loading = !listed.hasValue || shown.any((m) => m.loading);

    final children = <Widget>[
      // The filters sit in the title's line: no band of their own between the title and the list.
      TabTitle(
        l.mobile_agents_tab_title,
        actions: [
          if (devices.length > 1)
            _FilterMenu(
              all: l.mobile_agents_tab_all_computers,
              selected: computer,
              options: {for (final d in devices) d.nodeId: d.name},
              onSelected: (v) => setState(() => _computer = v),
            ),
          if (projects.length > 1)
            _FilterMenu(
              all: l.mobile_agents_tab_all_projects,
              selected: project,
              options: {for (final p in projects) p: p},
              onSelected: (v) => setState(() => _project = v),
            ),
        ],
      ),
      for (final m in shown)
        if (m.away)
          _pad(
            Padding(
              padding: const EdgeInsets.only(top: Space.sm),
              child: Row(
                children: [
                  Icon(Icons.cloud_off_rounded, size: 14, color: c.warning),
                  const SizedBox(width: Space.sm),
                  Expanded(
                    child: Text(
                      m.readAt == null
                          ? l.mobile_agents_tab_away(m.device.name)
                          : l.mobile_agents_tab_away_since(
                              m.device.name,
                              agoText(l, m.readAt!.millisecondsSinceEpoch),
                            ),
                      style: Theme.of(context).textTheme.bodySmall!
                          .copyWith(color: c.muted),
                    ),
                  ),
                ],
              ),
            ),
          ),
    ];
    AgentGroup? group;
    for (final row in rows) {
      if (row.group != group) {
        group = row.group;
        children.add(
          _pad(
            SectionHeader(switch (group) {
              AgentGroup.needsYou => l.mobile_crew_run_needs_you,
              AgentGroup.working => l.mobile_agents_agent_info_working,
              AgentGroup.idle => l.mobile_agents_agent_info_idle,
              AgentGroup.done => l.mobile_agents_agent_info_done,
            }, count: rows.where((r) => r.group == group).length),
          ),
        );
      }
      children.add(
        _pad(
          AgentRowTile(
            row,
            key: ValueKey('agent-${row.device.nodeId}-${row.pane}'),
            away: away.contains(row.device.nodeId),
          ),
        ),
      );
    }
    final Widget? state = rows.isNotEmpty
        ? null
        : loading
        ? const ListSkeleton()
        : devices.isEmpty
        ? EmptyState(
            title: l.mobile_agents_tab_no_computer,
            message: l.mobile_agents_tab_pair_first,
          )
        : away.length == shown.length
        ? null
        : EmptyState(
            title: l.mobile_agents_agent_hub_screen_no_agents_yet,
            message: l.mobile_agents_agent_hub_screen_start_one_from_project,
          );
    return Scaffold(
      body: SafeArea(
        bottom: false,
        child: RefreshIndicator(
          color: c.accent,
          onRefresh: () => _refresh(devices),
          child: ListView.builder(
            physics: const AlwaysScrollableScrollPhysics(),
            padding: const EdgeInsets.only(
              bottom: Space.xxl + kFloatingBarScrollPad,
            ),
            itemCount: children.length + (state == null ? 0 : 1),
            itemBuilder: (_, i) => i < children.length
                ? children[i]
                : SizedBox(height: 420, child: state),
          ),
        ),
      ),
    );
  }

  static Widget _pad(Widget child) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: Space.lg),
    child: child,
  );
}

/// A filter as one chip that opens its choices; [selected] null means [all].
class _FilterMenu extends StatelessWidget {
  const _FilterMenu({
    required this.all,
    required this.selected,
    required this.options,
    required this.onSelected,
  });

  final String all;
  final String? selected;

  /// Value to label.
  final Map<String, String> options;
  final void Function(String? value) onSelected;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final label = options[selected] ?? all;
    return PopupMenuButton<String>(
      tooltip: label,
      // A menu cannot return null as a choice: the empty string is "all".
      onSelected: (v) => onSelected(v.isEmpty ? null : v),
      itemBuilder: (_) => [
        PopupMenuItem(value: '', child: Text(all)),
        for (final e in options.entries)
          PopupMenuItem(value: e.key, child: Text(e.value)),
      ],
      // As wide as its chip (it shares the title's line), as tall as a finger needs.
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: kMinInteractiveDimension),
        child: Center(
          widthFactor: 1,
          child: Padding(
            padding: const EdgeInsets.only(left: Space.sm),
            child: AtlasChip(
              label,
              leading: const ChipIcon(Icons.expand_more_rounded),
              tone: selected == null ? c.muted : c.accent,
              outlined: true,
              selected: selected != null,
            ),
          ),
        ),
      ),
    );
  }
}
