/// Organization inside a crew group (#698) as the phone reads it: a crewmate's place (`org` of `crewmate_list`), a
/// group's teams and mission (`group_list`). Tolerant like every crew reader: a key of an unexpected type is dropped,
/// never trusted. Nothing here grants anything: `reports_to` is no delegation rule.
library;

/// The `info.caps` entry of a crew server that has teams, charters and `reports_to`.
const crewOrgCap = 'crew_org';

/// The bounds hostd keeps; the editors stop typing there.
const maxOrgMission = 500;
const maxOrgEscalation = 1000;
const maxOrgOwns = 20;
const maxTeamName = 40;

List<String> _strings(Object? v) => [
  for (final s in (v as List<dynamic>?) ?? const [])
    if (s is String) s,
];

String? _text(Object? v) => v is String && v.isNotEmpty ? v : null;

/// What a crewmate is for, written by its owner. Rendered into its prompt; never a permission.
class OrgCharter {
  const OrgCharter({this.mission, this.owns = const [], this.escalation});
  final String? mission;

  /// Path globs it owns: advisory, a routing input.
  final List<String> owns;

  /// When to stop and ask, and whom.
  final String? escalation;

  bool get isEmpty => mission == null && owns.isEmpty && escalation == null;

  static OrgCharter? tryParse(Object? json) {
    if (json is! Map) return null;
    final c = OrgCharter(
      mission: _text(json['mission']),
      owns: _strings(json['owns']),
      escalation: _text(json['escalation']),
    );
    return c.isEmpty ? null : c;
  }

  /// The `charter` argument of `crewmate_org_set`.
  Map<String, Object?> toJson() => {
    if (mission != null) 'mission': mission,
    if (owns.isNotEmpty) 'owns': owns,
    if (escalation != null) 'escalation': escalation,
  };
}

/// Where a crewmate sits, as `crewmate_list` says it. hostd validated it: a dangling reference is absent.
class CrewmateOrg {
  const CrewmateOrg({this.team, this.reportsTo, this.charter});
  final String? team;
  final String? reportsTo;
  final OrgCharter? charter;

  /// Null for a crewmate with none of it (and on a server that sends no `org`).
  static CrewmateOrg? tryParse(Object? json) {
    if (json is! Map) return null;
    final o = CrewmateOrg(
      team: _text(json['team']),
      reportsTo: _text(json['reports_to']),
      charter: OrgCharter.tryParse(json['charter']),
    );
    return o.team == null && o.reportsTo == null && o.charter == null
        ? null
        : o;
  }
}

/// One team of a group, as `group_list` says it.
class CrewTeam {
  const CrewTeam({
    required this.id,
    required this.name,
    this.mission,
    this.members = const [],
    this.policyRules = 0,
    this.policyBudget = false,
    this.policyError,
  });
  final String id;
  final String name;
  final String? mission;

  /// Ids of its crewmates.
  final List<String> members;

  /// What its policy holds, as counts (the rules are read on the computer: a phone never writes policy).
  final int policyRules;
  final bool policyBudget;

  /// The team's policy file cannot be read: its members' calls wait for the owner.
  final String? policyError;

  /// Null for an entry without an id or a name: it is skipped, never thrown on.
  static CrewTeam? tryParse(Object? json) {
    if (json is! Map) return null;
    final id = json['id'];
    final name = json['name'];
    if (id is! String || id.isEmpty || name is! String) return null;
    final policy = json['policy'];
    return CrewTeam(
      id: id,
      name: name,
      mission: _text(json['mission']),
      members: _strings(json['members']),
      policyRules: policy is Map && policy['rules'] is num
          ? (policy['rules'] as num).toInt()
          : 0,
      policyBudget: policy is Map && policy['budget'] == true,
      policyError: policy is Map ? _text(policy['error']) : null,
    );
  }
}

List<CrewTeam> parseCrewTeams(Object? json) => [
  if (json is List)
    for (final t in json) ?CrewTeam.tryParse(t),
];
