import 'package:atlas_mobile/core/protocol/crew_org_models.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart'
    show
        approvalRecordsCap,
        crewmateStatusCap,
        groupConfigCap,
        groupStatusCap,
        resourcesCap,
        secretsCap,
        crewSessionCap,
        crewSessionSubjectCap,
        startGateCap;
import 'package:atlas_mobile/core/protocol/crew_capabilities.dart'
    show capabilitiesCap;
import 'package:atlas_mobile/core/protocol/crew_channels.dart' show channelsCap;
import 'package:atlas_mobile/core/protocol/crew_audit_chain.dart'
    show crewAuditChainCap;
import 'package:atlas_mobile/core/protocol/crew_people.dart'
    show crewInvitesCap, crewPeopleCap;
import 'package:atlas_mobile/core/protocol/crew_run.dart' show runEventsCap;
import 'package:atlas_mobile/core/protocol/image_rules.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/reply_error.dart';

/// The most a message carries (`info.limits`): `crew*` for a crewmate's task, the others for a chat and a
/// terminal. An Atlas that does not say has the ones below.
class HostLimits {
  const HostLimits({
    this.fileBytes = 50 * 1024 * 1024,
    this.files = 8,
    this.crewFileBytes = maxImageBytes,
    this.crewFiles = maxAttachments,
  });
  final int fileBytes;
  final int files;
  final int crewFileBytes;
  final int crewFiles;

  factory HostLimits.fromJson(Map<String, dynamic> j) {
    const d = HostLimits();
    int of(String key, int or) => (j[key] as num?)?.toInt() ?? or;
    return HostLimits(
      fileBytes: of('file_bytes', d.fileBytes),
      files: of('files', d.files),
      crewFileBytes: of('crew_file_bytes', d.crewFileBytes),
      crewFiles: of('crew_files', d.crewFiles),
    );
  }
}

/// What a computer says about its Atlas: the installed version, what it can do, and whether a newer one is
/// offered (`info.update`, from the computer's own update check; absent on an Atlas that does not report it).
class HostInfo {
  const HostInfo({
    required this.version,
    required this.caps,
    this.offered,
    this.channel,
    this.scopes,
    this.limits = const HostLimits(),
  });

  /// What a message may carry there.
  final HostLimits limits;

  /// `1.5.0-alpha.25`.
  final String version;
  final List<String> caps;

  /// The version its channel offers, when its update check knows one.
  final String? offered;
  final String? channel;

  /// What this phone may do there (`read`, `act`, `approve`, ...); null from an Atlas that does not say.
  final List<String>? scopes;

  /// An Atlas that says nothing is not held against the phone: its refusal is then what says it.
  bool get canAct => scopes?.contains('act') ?? true;
  bool get canApprove => scopes?.contains('approve') ?? true;

  /// One list and one chat for every agent.
  bool get hasOneAgent => caps.contains('one_agent');

  /// This Atlas can update itself when the phone asks (`atlas_update`).
  bool get canUpdateRemotely => caps.contains('update');

  /// This crew server has crewmate statuses (pause, resume, archive).
  bool get hasCrewmateStatus => caps.contains(crewmateStatusCap);

  /// This crew server binds an answer to the call it was given for (`action_hash`).
  bool get hasApprovalRecords => caps.contains(approvalRecordsCap);

  /// This crew server can pause a whole group (`group_pause`, `group_resume`).
  bool get hasGroupStatus => caps.contains(groupStatusCap);

  /// This crew server's groups carry instructions, secrets and defaults for new members (#805).
  bool get hasGroupConfig => caps.contains(groupConfigCap);

  /// This crew server has CPU, disk and heavy-job limits (`crewmate_resources`, #710).
  bool get hasResources => caps.contains(resourcesCap);

  /// This crew server has secrets as leases (#705): the profile lists them and can revoke one.
  bool get hasSecrets => caps.contains(secretsCap);

  /// This crew server has teams, charters and `reports_to` (#698).
  bool get hasOrg => caps.contains(crewOrgCap);

  /// This crew server has the limits of an automation, and routines are schedule automations (#690).
  bool get hasStartGate => caps.contains(startGateCap);

  /// Ready pull requests and watches (`crew_prs`, #1236, #1247).
  bool get hasPrs => caps.contains('crew_prs');

  /// This crew server has `session: fresh | continue` on a crewmate and its automations (#1063).
  bool get hasSession => caps.contains(crewSessionCap);

  /// This crew server also has `session: per_subject` (#1323).
  bool get hasSessionSubject => caps.contains(crewSessionSubjectCap);

  /// This crew server hash-chains its audit and can verify it and sign heads (R14).
  bool get hasAuditChain => caps.contains(crewAuditChainCap);

  /// This crew server pushes typed run events and lists what needs a person (`crew_run`, `crew_attention`).
  bool get hasRunEvents => caps.contains(runEventsCap);

  /// This crew server has the registry of external MCP servers and per-crewmate tool grants (#704).
  bool get hasCapabilities => caps.contains(capabilitiesCap);

  /// This crew server has results, cards and Telegram per person: escalation, a member's quiet hours and follows (#1315).
  bool get hasChannels => caps.contains(channelsCap);

  /// This crew server lists its people to every member and lets a member leave and give back their own devices (#1314).
  bool get hasPeople => caps.contains(crewPeopleCap);

  /// This crew server has invites: create, list, renew and revoke (#1313).
  bool get hasInvites => caps.contains(crewInvitesCap);

  /// A newer version is offered than the one installed.
  bool get updateAvailable => offered != null && offered != version;

  factory HostInfo.fromJson(Map<String, dynamic> j) {
    final update = (j['update'] as Map?)?.cast<String, dynamic>();
    return HostInfo(
      version: j['version'] as String? ?? 'unknown',
      caps: [for (final c in (j['caps'] as List?) ?? const []) '$c'],
      offered: update?['offered'] as String?,
      channel: update?['channel'] as String?,
      scopes: (j['scopes'] as List?)?.cast<String>(),
      limits: HostLimits.fromJson(
        (j['limits'] as Map?)?.cast<String, dynamic>() ?? const {},
      ),
    );
  }
}

/// [HostInfo] of [device], read once per connection (a reconnect reads it again: an update changes it).
final hostInfoProvider = FutureProvider.autoDispose.family<HostInfo, MacDevice>(
  (ref, device) async {
    final mux = await requireMux(ref, device);
    final resp = await mux.call('info');
    if (resp['ok'] != true) {
      throw StateError(replyError(resp, computer: true));
    }
    return HostInfo.fromJson((resp['data'] as Map).cast<String, dynamic>());
  },
);
