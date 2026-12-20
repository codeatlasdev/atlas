/// The people of a crew server as `member_list` and `invite_list` send them (#1254, #1313, #1314): who is on the server,
/// with which role and devices, and the invites nobody used yet. Parsed from the real replies of hostd
/// (`testdata/crew/member_list_people.json`, `member_list_former.json`); a reply that is not a list of people is `null`, never
/// "nobody here".
library;

/// `info.caps`: `member_leave`, `member_device_revoke`, `me`, `last_active` and `former`, and `member_list` for any member.
const crewPeopleCap = 'crew_people';

/// `info.caps`: `invite_create`, `invite_list`, `invite_renew`, `invite_revoke`.
const crewInvitesCap = 'crew_invites';

enum CrewRole {
  owner,
  operator,
  viewer;

  static CrewRole? tryParse(Object? v) => switch (v) {
    'owner' => owner,
    'operator' => operator,
    'viewer' => viewer,
    _ => null,
  };

  /// The wire name, as hostd writes it.
  String get wire => name;
}

/// One device of a person: a phone, or an Atlas Desktop paired over iroh.
class PersonDevice {
  const PersonDevice({
    required this.nodeId,
    required this.name,
    required this.connected,
    this.desktop = false,
    this.lastSeen,
  });

  final String nodeId;
  final String name;

  /// A stream from the device is open now.
  final bool connected;

  /// `kind: desktop`: an Atlas Desktop (a phone has no kind).
  final bool desktop;

  /// Unix seconds; null until it first connects.
  final int? lastSeen;

  static PersonDevice? from(Object? j) {
    if (j is! Map || j['node_id'] is! String) return null;
    return PersonDevice(
      nodeId: j['node_id'] as String,
      name: j['name'] as String? ?? '',
      connected: j['connected'] == true,
      desktop: j['kind'] == 'desktop',
      lastSeen: (j['last_seen'] as num?)?.toInt(),
    );
  }
}

class Person {
  const Person({
    required this.id,
    required this.name,
    required this.role,
    required this.createdAt,
    this.named,
    this.githubLogin,
    this.invitedBy,
    this.lastActive,
    this.devices,
  });

  /// `owner`, or `m-` and eight hex digits.
  final String id;
  final String name;
  final CrewRole role;

  /// Unix seconds; 0 for the owner.
  final int createdAt;

  /// The owner's entry only: they gave a name. `false`: "Owner" is hostd's placeholder, not a name.
  final bool? named;
  final String? githubLogin;
  final String? invitedBy;

  /// Unix seconds: the latest of their devices' `last_seen`; null when none was ever seen.
  final int? lastActive;

  /// Their devices still paired. NULL when the asker may not see them (a member sees only their own): "not shown",
  /// which is not the same as "none".
  final List<PersonDevice>? devices;

  bool get isOwner => id == 'owner';

  /// An owner nobody named: hostd's English placeholder is not shown.
  bool get unnamedOwner => isOwner && named == false;

  static Person? from(Object? j) {
    if (j is! Map || j['id'] is! String || j['name'] is! String) return null;
    final role = CrewRole.tryParse(j['role']);
    if (role == null) return null;
    final gh = j['github'];
    final devices = j['devices'];
    return Person(
      id: j['id'] as String,
      name: j['name'] as String,
      role: role,
      createdAt: (j['created_at'] as num?)?.toInt() ?? 0,
      named: j['named'] as bool?,
      githubLogin: gh is Map ? gh['login'] as String? : null,
      invitedBy: j['invited_by'] as String?,
      lastActive: (j['last_active'] as num?)?.toInt(),
      devices: devices is List
          ? [for (final d in devices) ?PersonDevice.from(d)]
          : null,
    );
  }
}

/// Someone who was removed or left: what a record that still carries their id names them by.
class FormerPerson {
  const FormerPerson({required this.id, required this.name});
  final String id;
  final String name;
}

/// One role of `member_list.roles`: the abilities it has and the ones it lacks, in hostd's order.
class RoleRow {
  const RoleRow({required this.role, required this.can, required this.cannot});
  final CrewRole role;
  final List<String> can;
  final List<String> cannot;
}

class CrewPeople {
  const CrewPeople({
    required this.me,
    this.active = false,
    required this.members,
    required this.former,
    required this.roles,
  });

  /// The id of whoever asked.
  final String me;

  /// Whether any member besides the owner is on record.
  final bool active;
  final List<Person> members;
  final List<FormerPerson> former;
  final List<RoleRow> roles;

  bool get isOwner => me == 'owner';

  /// More than one person on the server: the chat names its authors (#1316). One person reads exactly as it did.
  bool get shared => active && members.length > 1;

  /// The role of whoever asked; the owner's when the list does not say (hostd enforces whatever this guesses).
  CrewRole get myRole =>
      members.where((p) => p.id == me).firstOrNull?.role ?? CrewRole.owner;

  /// The owner first; for a member their own entry first, so what they can act on is the first thing they see.
  List<Person> get ordered {
    if (isOwner) return members;
    final mine = members.where((p) => p.id == me).toList();
    return [...mine, ...members.where((p) => p.id != me)];
  }

  /// Who [id] is for a record that carries only the id: the member, someone who left, or null.
  String? nameOf(String id) {
    final m = members.where((p) => p.id == id).firstOrNull;
    if (m != null) return m.name;
    return former.where((f) => f.id == id).firstOrNull?.name;
  }

  /// Whether the asker may give back a device of [who]: the owner any, a member their own.
  bool canRevoke(Person who) => isOwner || who.id == me;

  /// `member_list`'s reply, or null when it is not one.
  static CrewPeople? parse(Object? raw) {
    if (raw is! Map || raw['members'] is! List || raw['me'] is! String) {
      return null;
    }
    final members = [for (final m in raw['members'] as List) ?Person.from(m)];
    if (!members.any((p) => p.id == 'owner')) return null;
    List<String> strings(Object? v) => [
      if (v is List)
        for (final x in v)
          if (x is String) x,
    ];
    return CrewPeople(
      me: raw['me'] as String,
      active: raw['active'] == true,
      members: members,
      former: [
        for (final f in (raw['former'] as List?) ?? const [])
          if (f is Map && f['id'] is String && f['name'] is String)
            FormerPerson(id: f['id'] as String, name: f['name'] as String),
      ],
      roles: [
        for (final r in (raw['roles'] as List?) ?? const [])
          if (r is Map && CrewRole.tryParse(r['role']) != null)
            RoleRow(
              role: CrewRole.tryParse(r['role'])!,
              can: strings(r['can']),
              cannot: strings(r['cannot']),
            ),
      ],
    );
  }
}

/// An invite nobody used yet (`invite_list`). The server keeps only a hash of the token: its link cannot be read back.
class InviteRecord {
  const InviteRecord({
    required this.id,
    required this.role,
    required this.expiresAt,
    required this.createdBy,
    required this.locked,
    this.name,
  });

  final String id;
  final CrewRole role;
  final String? name;

  /// Unix seconds.
  final int expiresAt;
  final String createdBy;

  /// Five wrong tries: it cannot be redeemed, only revoked.
  final bool locked;

  static List<InviteRecord>? parseList(Object? raw) {
    if (raw is! Map || raw['invites'] is! List) return null;
    return [
      for (final i in raw['invites'] as List)
        if (i is Map &&
            i['id'] is String &&
            (i['role'] == 'operator' || i['role'] == 'viewer'))
          InviteRecord(
            id: i['id'] as String,
            role: CrewRole.tryParse(i['role'])!,
            name: (i['name'] as String?)?.isEmpty ?? true
                ? null
                : i['name'] as String,
            expiresAt: (i['expires_at'] as num?)?.toInt() ?? 0,
            createdBy: i['created_by'] as String? ?? 'owner',
            locked: i['state'] == 'locked',
          ),
    ];
  }
}
