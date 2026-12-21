/// The reads and writes behind the People screen (#1314): `member_list`, the owner's pending invites and what any member may do
/// about themselves (`member_device_revoke`, `member_leave`). Every call goes to the crew server of [MacDevice] and throws with
/// the server's own message when it refuses; hostd decides who may do what.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';

/// The people of [device]'s crew server, or null when its Atlas is from before People (no `crew_people` cap): the screen says so
/// instead of calling a command it does not have.
final crewPeopleProvider = FutureProvider.autoDispose
    .family<CrewPeople?, MacDevice>((ref, device) async {
      final info = await ref.watch(hostInfoProvider(device).future);
      if (!info.hasPeople) return null;
      final people = CrewPeople.parse(
        await callCrew(ref, device, 'member_list'),
      );
      if (people == null) {
        throw StateError(
          'the server answered with something that is not a list of people',
        );
      }
      return people;
    });

/// The role of the person holding this phone on [device]'s crew server; null until read, or when the server cannot say
/// (nothing is limited then: hostd refuses what is not allowed).
final crewRoleProvider = Provider.autoDispose.family<CrewRole?, MacDevice>(
  (ref, device) => ref.watch(crewPeopleProvider(device)).value?.myRole,
);

/// The owner's pending invites; empty for anyone else and for a server with no invites.
final crewInvitesProvider = FutureProvider.autoDispose
    .family<List<InviteRecord>, MacDevice>((ref, device) async {
      final people = await ref.watch(crewPeopleProvider(device).future);
      final info = await ref.watch(hostInfoProvider(device).future);
      if (people == null || !people.isOwner || !info.hasInvites) {
        return const [];
      }
      final list = InviteRecord.parseList(
        await callCrew(ref, device, 'invite_list'),
      );
      if (list == null) {
        throw StateError(
          'the server answered with something that is not a list of invites',
        );
      }
      return list;
    });

/// `cmd` from a widget's `ref`: the `data` of the reply, or a [StateError] with the server's own reason.
Future<Map<String, dynamic>> _call(
  WidgetRef ref,
  MacDevice device,
  String cmd, [
  Map<String, dynamic> args = const {},
]) async {
  final mux = await requireMuxOf(ref, device);
  final resp = await mux.call(cmd, args);
  if (resp['ok'] != true) {
    throw StateError(replyError(resp));
  }
  return (resp['data'] as Map?)?.cast<String, dynamic>() ?? const {};
}

/// Give back a device (the owner's: any; a member's: their own) and read the list again.
Future<void> revokePersonDevice(
  WidgetRef ref,
  MacDevice device,
  String nodeId,
) async {
  try {
    await _call(ref, device, 'member_device_revoke', {'node_id': nodeId});
  } finally {
    ref.invalidate(crewPeopleProvider(device));
  }
}

/// A member takes themselves off the server. Their devices are cut off with it, this phone's included: the connection
/// ends and the request may never see its answer, so the list is not read again here.
Future<void> leaveCrewServer(WidgetRef ref, MacDevice device) =>
    _call(ref, device, 'member_leave');

/// The new link of invite [id] (the one it had stops working).
Future<String> renewInviteLink(
  WidgetRef ref,
  MacDevice device,
  String id,
) async {
  final data = await _call(ref, device, 'invite_renew', {'id': id});
  final link = data['link'];
  if (link is! String || link.isEmpty) {
    throw StateError(phoneL10n().mobile_app_invite_made_no_link);
  }
  return link;
}

Future<void> revokeInvite(WidgetRef ref, MacDevice device, String id) async {
  try {
    await _call(ref, device, 'invite_revoke', {'id': id});
  } finally {
    ref.invalidate(crewInvitesProvider(device));
  }
}
