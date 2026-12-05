/// Crew groups (#804) on the phone: the groups of each crew server (`group_list`, `Read` scope) and the Crew
/// tab's logbook by group, every group naming its server. A crewmate of the default group (no `group`, or one that
/// names a group the server did not list) stays under its server, in the plain logbook, so no crewmate is ever hidden
/// and a server with no groups looks as it always did.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/providers/push_events_provider.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

/// One crew group of one crew server, as `group_list` says it. Keys this build does not know are ignored.
class CrewGroup {
  const CrewGroup({
    required this.id,
    required this.name,
    this.projects = const [],
    this.members = const [],
    this.status = 'active',
  });
  final String id;
  final String name;

  /// Normalized repository URLs of the group's project.
  final List<String> projects;

  /// Ids of its crewmates.
  final List<String> members;

  /// `active` or `paused` (#685). A status this build does not know reads as paused: the safe reading of a
  /// newer server's hold. A server before group statuses sends none: active.
  final String status;
  bool get isPaused => status != 'active';

  static List<String> _strings(Object? v) => [
    for (final s in (v as List<dynamic>?) ?? const [])
      if (s is String) s,
  ];

  /// Null for an entry without an id or a name: it is skipped, never thrown on.
  static CrewGroup? tryParse(Object? json) {
    if (json is! Map) return null;
    final id = json['id'];
    final name = json['name'];
    if (id is! String || id.isEmpty || name is! String) return null;
    return CrewGroup(
      id: id,
      name: name,
      projects: _strings(json['projects']),
      members: _strings(json['members']),
      status: json['status'] is String ? json['status'] as String : 'active',
    );
  }
}

/// The groups of a `group_list` reply's `data`; anything that is not a reply is no groups.
List<CrewGroup> parseCrewGroups(Object? data) {
  final list = data is Map ? data['groups'] : null;
  return [
    if (list is List)
      for (final g in list) ?CrewGroup.tryParse(g),
  ];
}

/// Whether [device] is a crew server that can pause a group: the header offers the button only then.
final groupStatusSupportedProvider = Provider.autoDispose
    .family<bool, MacDevice>(
      (ref, device) =>
          ref.watch(hostInfoProvider(device)).value?.hasGroupStatus ?? false,
    );

/// Pauses or resumes one group (`group_pause` / `group_resume`, `Act` scope): its members' running tasks are
/// cancelled and their queues and automations held, whatever the members' own status is. The groups are read
/// again at once and on every other client by `group_changed`. Throws [DeviceUnavailable] when the computer
/// cannot be reached and a [HostRefusal] when the server refuses.
Future<void> setGroupPaused(
  WidgetRef ref,
  MacDevice device,
  String groupId, {
  required bool paused,
}) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(paused ? 'group_pause' : 'group_resume', {
    'id': groupId,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewGroupsProvider(device));
  ref.invalidate(crewProvider(device));
}

/// The repositories a person typed for a group (#806): URLs separated by spaces or commas; `-` alone is the empty
/// list, "any repository". hostd normalizes them and refuses what is not a repository URL.
List<String> parseGroupProjects(String text) {
  final parts = text
      .split(RegExp(r'[\s,]+'))
      .where((p) => p.isNotEmpty)
      .toList();
  return parts.length == 1 && parts[0] == '-' ? const [] : parts;
}

/// Replaces a group's repositories (`group_update`, `Act` scope): its members' checkouts and GitHub automations
/// can only be inside them. The groups are read again at once and on every other client by `group_changed`. Throws
/// [DeviceUnavailable] when the computer cannot be reached and a [HostRefusal] when the server refuses (a bad URL).
Future<void> setGroupProjects(
  WidgetRef ref,
  MacDevice device,
  String groupId,
  List<String> projects,
) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call('group_update', {
    'id': groupId,
    'projects': projects,
  });
  if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
  ref.invalidate(crewGroupsProvider(device));
}

/// The groups of one crew server. An older crew server (no `group_list`), a computer that is no crew server and a
/// failed read are all "no groups": the crew list is what says whether the server is reachable. Read again when the
/// crew list is (it watches it) and on `group_changed`.
final crewGroupsProvider = FutureProvider.autoDispose
    .family<List<CrewGroup>, MacDevice>((ref, device) async {
      ref.listen(devicePushEventsProvider(device), (_, ev) {
        if (ev.hasValue && ev.value!['ev'] == 'group_changed') {
          ref.invalidateSelf();
        }
      });
      try {
        final crew = await ref.watch(crewProvider(device).future);
        if (!crew.isCrewServer) return const <CrewGroup>[];
        final mux = await requireMux(ref, device);
        final resp = await mux.call('group_list', {});
        if (resp['ok'] != true) return const <CrewGroup>[];
        return parseCrewGroups(resp['data']);
      } on Object {
        return const <CrewGroup>[];
      }
    });

/// A group of one server with the crewmates that are in it.
typedef CrewGroupSection = ({
  MacDevice device,
  String hostName,
  CrewGroup group,
  List<CrewEntry> entries,
});

/// The logbook split by group: [groups] in the order of [servers] (each server's groups in its order, an empty
/// group included) and [rest], the crewmates of no listed group, in the order of [entries].
({List<CrewGroupSection> groups, List<CrewEntry> rest}) groupCrewEntries(
  List<CrewEntry> entries,
  List<({MacDevice device, String hostName, List<CrewGroup> groups})> servers,
) {
  final known = {
    for (final s in servers) s.device.nodeId: {for (final g in s.groups) g.id},
  };
  final groups = <CrewGroupSection>[
    for (final s in servers)
      for (final g in s.groups)
        (
          device: s.device,
          hostName: s.hostName,
          group: g,
          entries: [
            for (final e in entries)
              if (e.device.nodeId == s.device.nodeId &&
                  e.crewmate.group == g.id)
                e,
          ],
        ),
  ];
  final rest = [
    for (final e in entries)
      if (e.crewmate.group == null ||
          !(known[e.device.nodeId]?.contains(e.crewmate.group) ?? false))
        e,
  ];
  return (groups: groups, rest: rest);
}
