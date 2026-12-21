/// The replies of the invite commands (`invite_create`, `invite_preview`, `invite_redeem`) and how a refusal reads.
library;

import 'package:atlas_mobile/core/protocol/reply_error.dart';

/// A crewmate on the join sheet: a face's worth of it.
class InviteCrewmate {
  const InviteCrewmate({
    required this.id,
    required this.name,
    required this.role,
  });
  final String id;
  final String name;

  /// What it does, in the owner's words.
  final String role;

  factory InviteCrewmate.fromJson(Map<String, dynamic> j) => InviteCrewmate(
    id: j['id'] as String? ?? '',
    name: j['name'] as String? ?? '',
    role: j['role'] as String? ?? '',
  );
}

List<String> _strings(Object? v) =>
    (v as List?)?.whereType<String>().toList() ?? const [];

/// `invite_preview`: what the join sheet shows before anyone joins.
class InvitePreview {
  const InvitePreview({
    required this.role,
    required this.serverName,
    required this.can,
    required this.cannot,
    required this.crewmates,
    this.name,
    this.note,
    this.ownerName,
    this.invitedBy,
  });

  final String role;
  final String? name;
  final String? note;
  final String serverName;

  /// The owner's name, only when they gave one (`owner.named`).
  final String? ownerName;
  final String? invitedBy;
  final List<String> can;
  final List<String> cannot;
  final List<InviteCrewmate> crewmates;

  /// Who invites, for "X invited you": the owner by name, else the person who made it.
  String? get who => ownerName ?? invitedBy;

  factory InvitePreview.fromJson(Map<String, dynamic> j) {
    final owner = (j['owner'] as Map?)?.cast<String, dynamic>() ?? const {};
    final by = (j['invited_by'] as Map?)?.cast<String, dynamic>();
    final named = owner['named'] == true;
    return InvitePreview(
      role: j['role'] as String? ?? 'viewer',
      name: j['name'] as String?,
      note: j['note'] as String?,
      serverName: ((j['server'] as Map?)?['name'] as String?) ?? '',
      ownerName: named ? owner['name'] as String? : null,
      invitedBy: by?['id'] == 'owner' ? null : by?['name'] as String?,
      can: _strings(j['can']),
      cannot: _strings(j['cannot']),
      crewmates: [
        for (final c in (j['crewmates'] as List?) ?? const [])
          InviteCrewmate.fromJson((c as Map).cast<String, dynamic>()),
      ],
    );
  }
}

/// `invite_create`: the only moment the token exists outside the invitee's copy.
class InviteCreated {
  const InviteCreated({
    required this.id,
    required this.role,
    required this.expiresAt,
    required this.code,
    required this.link,
    required this.node,
    required this.can,
    required this.cannot,
    this.name,
    this.ownerName,
  });

  final String id;
  final String role;
  final String? name;

  /// Unix seconds.
  final int expiresAt;
  final String code;
  final String link;
  final String node;
  final List<String> can;
  final List<String> cannot;

  /// The owner's name when they gave one: the message is written in the first person otherwise.
  final String? ownerName;

  factory InviteCreated.fromJson(Map<String, dynamic> j) {
    final inv = (j['invite'] as Map).cast<String, dynamic>();
    final owner = (j['owner'] as Map?)?.cast<String, dynamic>() ?? const {};
    return InviteCreated(
      id: inv['id'] as String,
      role: inv['role'] as String,
      name: inv['name'] as String?,
      expiresAt: (inv['expires_at'] as num).toInt(),
      code: j['code'] as String? ?? '',
      link: j['link'] as String? ?? '',
      node: j['node'] as String? ?? '',
      can: _strings(j['can']),
      cannot: _strings(j['cannot']),
      ownerName: owner['named'] == true ? owner['name'] as String? : null,
    );
  }
}

/// Why an invite did not work: hostd's `crew.invite.*` code, or the transport.
enum InviteProblem {
  invalid,
  expired,
  used,
  revoked,
  locked,
  githubUnknown,
  githubUnreachable,
  unreachable,
  other,
}

/// A refused or failed invite request.
class InviteRefusal implements Exception {
  const InviteRefusal(this.problem, this.message, {this.args = const {}});
  final InviteProblem problem;

  /// hostd's own English text, for "Details".
  final String message;
  final Map<String, dynamic> args;

  /// The owner's name hostd put in the refusal, to say who to ask.
  String? get owner => args['owner'] as String?;

  /// Whether the invite is over for good (the owner makes another).
  bool get ended => switch (problem) {
    InviteProblem.expired ||
    InviteProblem.used ||
    InviteProblem.revoked ||
    InviteProblem.locked => true,
    _ => false,
  };

  /// A reply with `ok: false`.
  factory InviteRefusal.fromReply(Map<String, dynamic> r) {
    final args = (r['args'] as Map?)?.cast<String, dynamic>() ?? const {};
    final problem = switch (r['code']) {
      'crew.invite.invalid' => InviteProblem.invalid,
      'crew.invite.expired' => InviteProblem.expired,
      'crew.invite.used' => InviteProblem.used,
      'crew.invite.revoked' => InviteProblem.revoked,
      'crew.invite.locked' => InviteProblem.locked,
      'crew.invite.github' =>
        args['why'] == 'unknown'
            ? InviteProblem.githubUnknown
            : InviteProblem.githubUnreachable,
      _ => InviteProblem.other,
    };
    return InviteRefusal(problem, replyError(r), args: args);
  }

  @override
  String toString() => message;
}
