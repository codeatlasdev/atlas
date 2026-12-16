/// The organization as an outline (#698, Scenario H on the phone): per group its mission, per team a section, the
/// crewmates inside it indented by who they report to. A pure join of what hostd said (`group_list`, `crewmate_list`,
/// the tasks of the crewmates that are busy): the graph is a view, never the model, and a phone gets an outline
/// because a pan-and-zoom canvas is neither readable nor reachable by a screen reader.
///
/// Nothing is hidden because it does not resolve: a crewmate whose team is not one of its group's is listed under "no
/// team", and one whose manager is outside the group is a root that says so.
library;

import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// One crewmate in the outline.
typedef OrgRow = ({
  CrewEntry entry,

  /// How far in: 0 for a crewmate that reports to nobody in this team.
  int indent,

  /// Its manager's name when that crewmate is in another team or none: indentation cannot show it.
  String? reportsTo,

  /// It names a manager that is not in this group: hostd ignores such an edge.
  bool managerOutside,

  /// Who it is handing work to now: `(name, what)` of each delegation that is not over.
  List<({String name, String what})> handing,
});

/// A team's section; [team] is null for the crewmates of no team.
typedef OrgColumn = ({CrewTeam? team, List<OrgRow> rows});

/// One group (or the crewmates of no group of one server) with its teams.
typedef OrgLane = ({
  MacDevice device,
  String hostName,
  CrewGroup? group,
  List<OrgColumn> columns,
});

const _inFlight = {'queued', 'running', 'waiting_action'};

/// The outline of every crew server. [tasks] are the tasks of the crewmates that were asked for them, by
/// `nodeId/crewmateId`: without them nothing is shown as handed over.
List<OrgLane> buildOrgLanes(
  List<CrewEntry> entries,
  List<({MacDevice device, String hostName, List<CrewGroup> groups})> servers, {
  Map<String, List<CrewmateTask>> tasks = const {},
}) {
  final split = groupCrewEntries(entries, servers);
  final lanes = <OrgLane>[];
  for (final g in split.groups) {
    lanes.add((
      device: g.device,
      hostName: g.hostName,
      group: g.group,
      columns: _columns(g.group.teams, g.entries, tasks),
    ));
  }
  // The crewmates of no group, one lane per server, in the order of the servers.
  for (final s in servers) {
    final rest = [
      for (final e in split.rest)
        if (e.device.nodeId == s.device.nodeId) e,
    ];
    if (rest.isEmpty) continue;
    lanes.add((
      device: s.device,
      hostName: s.hostName,
      group: null,
      columns: _columns(const [], rest, tasks),
    ));
  }
  return lanes;
}

List<OrgColumn> _columns(
  List<CrewTeam> teams,
  List<CrewEntry> entries,
  Map<String, List<CrewmateTask>> tasks,
) {
  final known = {for (final t in teams) t.id};
  final byId = {for (final e in entries) e.crewmate.id: e};
  // The delegations of this lane that are not over: sender id -> (recipient, what).
  final handed = <String, List<({String name, String what})>>{};
  for (final e in entries) {
    final list = tasks['${e.device.nodeId}/${e.crewmate.id}'] ?? const [];
    for (final t in list) {
      final from = t.delegatedFrom;
      if (from == null || !_inFlight.contains(t.state)) continue;
      if (!byId.containsKey(from)) continue;
      handed.putIfAbsent(from, () => []).add((
        name: e.crewmate.name,
        what: _headline(t),
      ));
    }
  }
  List<OrgRow> rowsOf(List<CrewEntry> members) {
    final ids = {for (final m in members) m.crewmate.id};
    final children = <String, List<CrewEntry>>{};
    final roots = <CrewEntry>[];
    for (final m in members) {
      final boss = m.crewmate.org?.reportsTo;
      if (boss != null && ids.contains(boss) && boss != m.crewmate.id) {
        children.putIfAbsent(boss, () => []).add(m);
      } else {
        roots.add(m);
      }
    }
    int byName(CrewEntry a, CrewEntry b) {
      final c = a.crewmate.name.toLowerCase().compareTo(
        b.crewmate.name.toLowerCase(),
      );
      return c != 0 ? c : a.crewmate.id.compareTo(b.crewmate.id);
    }

    roots.sort(byName);
    final rows = <OrgRow>[];
    final seen = <String>{};
    void walk(CrewEntry e, int indent) {
      if (!seen.add(e.crewmate.id)) return;
      final boss = e.crewmate.org?.reportsTo;
      final inGroup = boss != null && byId.containsKey(boss);
      final here = boss != null && ids.contains(boss);
      rows.add((
        entry: e,
        indent: indent,
        reportsTo: inGroup && !here ? byId[boss]!.crewmate.name : null,
        managerOutside: boss != null && !inGroup,
        handing: handed[e.crewmate.id] ?? const [],
      ));
      final kids = [...?children[e.crewmate.id]]..sort(byName);
      for (final k in kids) {
        walk(k, indent + 1);
      }
    }

    for (final r in roots) {
      walk(r, 0);
    }
    // A cycle on a list hostd did not validate has no root: its crewmates are still listed.
    for (final m in [...members]..sort(byName)) {
      walk(m, 0);
    }
    return rows;
  }

  final columns = <OrgColumn>[
    for (final t in teams)
      (
        team: t,
        rows: rowsOf([
          for (final e in entries)
            if (e.crewmate.org?.team == t.id) e,
        ]),
      ),
  ];
  final unplaced = [
    for (final e in entries)
      if (e.crewmate.org?.team == null || !known.contains(e.crewmate.org!.team))
        e,
  ];
  if (teams.isEmpty || unplaced.isNotEmpty) {
    columns.add((team: null, rows: rowsOf(unplaced)));
  }
  return columns;
}

/// The first line of a task's title (or prompt), cut: what a delegation is called.
String _headline(CrewmateTask t) {
  final line = (t.title ?? t.prompt).split('\n').first.trim();
  return line.length > 80 ? '${line.substring(0, 79)}\u2026' : line;
}
