/// The organization on the phone (#698, Scenario H): every crew server's groups with their mission, the teams in
/// them, the crewmates inside each team indented by who they report to, what each is doing now, and the delegations
/// in flight. An outline, not a canvas: it reads aloud, reaches with a thumb and needs no pan or zoom. Built by
/// `buildOrgLanes` from what hostd already says. A tap opens the crewmate; the group's header edits its teams.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/org/org_calls.dart';
import 'package:atlas_mobile/features/crew/org/org_outline.dart';
import 'package:atlas_mobile/features/crew/org/org_teams_sheet.dart';

class OrgScreen extends ConsumerWidget {
  const OrgScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final devices = ref.watch(crewDevicesProvider).value ?? const <MacDevice>[];
    final entries = <CrewEntry>[];
    final servers =
        <({MacDevice device, String hostName, List<CrewGroup> groups})>[];
    var olderServer = false;
    for (final device in devices) {
      final crew = ref.watch(crewProvider(device)).value;
      if (crew == null || !crew.isCrewServer) continue;
      final online =
          ref.watch(connectionNotifierProvider(device)).value != null;
      for (final c in crew.crewmates) {
        entries.add((
          crewmate: c,
          device: device,
          hostName: crew.hostName,
          online: online,
        ));
      }
      servers.add((
        device: device,
        hostName: crew.hostName,
        groups: ref.watch(crewGroupsProvider(device)).value ?? const [],
      ));
      if (!ref.watch(orgSupportedProvider(device))) olderServer = true;
    }
    // The tasks of the crewmates that are busy: where a delegation in flight shows. An idle crewmate has none.
    final tasks = <String, List<CrewmateTask>>{};
    for (final e in entries) {
      if (e.crewmate.state == 'idle' && e.crewmate.queued == 0) continue;
      final t = ref.watch(crewmateTasksProvider((e.device, e.crewmate.id)));
      final list = t.value;
      if (list != null) tasks['${e.device.nodeId}/${e.crewmate.id}'] = list;
    }
    final lanes = buildOrgLanes(entries, servers, tasks: tasks);
    final needsGroup =
        servers.isNotEmpty &&
        servers.every(
          (s) => s.groups.isEmpty && ref.watch(orgSupportedProvider(s.device)),
        );
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    return Scaffold(
      appBar: AppBar(title: Text(l.mobile_crew_org_title)),
      body: lanes.isEmpty
          ? EmptyState(
              title: l.mobile_crew_org_title,
              message: l.mobile_crew_org_empty,
            )
          : ListView(
              padding: EdgeInsets.fromLTRB(
                Space.lg,
                0,
                Space.lg,
                Space.xl + MediaQuery.paddingOf(context).bottom,
              ),
              children: [
                if (needsGroup)
                  Padding(
                    padding: const EdgeInsets.only(top: Space.md),
                    child: Text(
                      l.mobile_crew_org_needs_group,
                      style: text.bodyMedium!.copyWith(color: c.muted),
                    ),
                  ),
                if (olderServer)
                  Padding(
                    padding: const EdgeInsets.only(top: Space.md),
                    child: Text(
                      l.mobile_crew_org_older_server,
                      style: text.bodyMedium!.copyWith(color: c.muted),
                    ),
                  ),
                for (final lane in lanes) _Lane(lane: lane),
              ],
            ),
    );
  }
}

class _Lane extends ConsumerWidget {
  const _Lane({required this.lane});
  final OrgLane lane;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final group = lane.group;
    final editable =
        group != null && ref.watch(orgSupportedProvider(lane.device));
    return Semantics(
      container: true,
      label: group == null
          ? l.mobile_crew_org_lane_default(lane.hostName)
          : l.mobile_crew_org_lane_group(group.name, lane.hostName),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SectionHeader(
            group == null
                ? l.mobile_crew_org_lane_default(lane.hostName)
                : l.mobile_crew_org_lane_group(group.name, lane.hostName),
            trailing: editable
                ? IconButton(
                    tooltip: l.mobile_crew_org_teams_edit(group.name),
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.groups_2_outlined),
                    onPressed: () => showOrgTeamsSheet(
                      context,
                      device: lane.device,
                      group: group,
                    ),
                  )
                : null,
          ),
          if (group?.mission != null)
            Padding(
              padding: const EdgeInsets.only(bottom: Space.sm),
              child: Text(
                group!.mission!,
                style: text.bodyMedium!.copyWith(color: c.muted),
              ),
            ),
          for (final col in lane.columns) _Column(lane: lane, column: col),
        ],
      ),
    );
  }
}

class _Column extends StatelessWidget {
  const _Column({required this.lane, required this.column});
  final OrgLane lane;
  final OrgColumn column;

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final team = column.team;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.only(top: Space.sm),
          child: Semantics(
            header: true,
            child: Text(
              team?.name ?? l.mobile_crew_org_no_team,
              style: text.titleSmall!.copyWith(fontWeight: FontWeight.w600),
            ),
          ),
        ),
        if (team?.mission != null)
          Text(team!.mission!, style: text.bodySmall!.copyWith(color: c.muted)),
        if (team != null)
          Text(
            [
              if (team.policyError != null)
                l.mobile_crew_org_policy_error
              else ...[
                if (team.policyRules > 0)
                  l.mobile_crew_org_policy_rules(team.policyRules),
                if (team.policyBudget) l.mobile_crew_org_policy_budget,
              ],
            ].join(' · '),
            style: text.bodySmall!.copyWith(
              color: team.policyError != null ? c.warning : c.muted,
            ),
          ),
        const SizedBox(height: Space.xs),
        if (column.rows.isEmpty)
          Padding(
            padding: const EdgeInsets.only(bottom: Space.sm),
            child: Text(
              l.mobile_crew_org_team_empty,
              style: text.bodySmall!.copyWith(color: c.muted),
            ),
          ),
        for (final row in column.rows) _Row(row: row),
      ],
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({required this.row});
  final OrgRow row;

  String _state(BuildContext context) {
    final l = context.l10n;
    final c = row.entry.crewmate;
    if (c.status == 'archived') return l.mobile_crew_org_state_archived;
    if (c.status == 'paused') return l.mobile_crew_org_state_paused;
    return switch (c.state) {
      'needs_you' => l.mobile_crew_org_state_needs_you,
      'working' => l.mobile_crew_org_state_working,
      _ => l.mobile_crew_org_state_idle,
    };
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final text = Theme.of(context).textTheme;
    final crewmate = row.entry.crewmate;
    final needs = crewmate.state == 'needs_you';
    final state = _state(context);
    final work = crewmate.runningTask != null
        ? null
        : crewmate.queued > 0
        ? l.mobile_crew_org_queued(crewmate.queued)
        : null;
    return Padding(
      padding: EdgeInsets.only(left: row.indent * Space.xl, bottom: Space.xs),
      child: Material(
        color: c.raised,
        borderRadius: BorderRadius.circular(Space.radiusSm),
        child: InkWell(
          borderRadius: BorderRadius.circular(Space.radiusSm),
          onTap: () => context.push(
            '/crew/${row.entry.device.nodeId}/${crewmate.id}',
            extra: {'device': row.entry.device},
          ),
          child: Semantics(
            button: true,
            label: l.mobile_crew_org_row_label(
              crewmate.name,
              crewmate.role,
              state,
            ),
            excludeSemantics: true,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: Space.md,
                vertical: Space.sm,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  // Side by side while both fit; with large text the state goes under the name.
                  SizedBox(
                    width: double.infinity,
                    child: Wrap(
                      alignment: WrapAlignment.spaceBetween,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      spacing: Space.sm,
                      children: [
                        Text(
                          crewmate.name,
                          overflow: TextOverflow.ellipsis,
                          style: text.titleSmall!.copyWith(
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        Text(
                          state,
                          style: text.bodySmall!.copyWith(
                            color: needs ? c.warning : c.muted,
                            fontWeight: needs ? FontWeight.w600 : null,
                          ),
                        ),
                      ],
                    ),
                  ),
                  if (crewmate.role.isNotEmpty)
                    Text(
                      crewmate.role,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: text.bodySmall!.copyWith(color: c.muted),
                    ),
                  if (work != null)
                    Text(work, style: text.bodySmall!.copyWith(color: c.muted)),
                  if (row.reportsTo != null)
                    Text(
                      l.mobile_crew_org_reports_to(row.reportsTo!),
                      style: text.bodySmall!.copyWith(color: c.muted),
                    ),
                  if (row.managerOutside)
                    Text(
                      l.mobile_crew_org_manager_outside,
                      style: text.bodySmall!.copyWith(color: c.muted),
                    ),
                  for (final h in row.handing)
                    Text(
                      l.mobile_crew_org_handing(h.name, h.what),
                      style: text.bodySmall!.copyWith(color: c.accent),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
