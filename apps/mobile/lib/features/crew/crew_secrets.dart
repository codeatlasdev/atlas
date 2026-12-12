/// Secrets as leases (R8, #705) on the phone: a crewmate's or a group's secrets with how an agent gets each (a lease it
/// reads one command at a time, or the environment) and whether the owner revoked it. The server sends names and state,
/// never a value (`testdata/crew/crew_secrets.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::secrets`).
/// The phone may revoke (`Act`); restoring and moving a secret to the environment are the owner's, at the computer.
library;

/// One secret as the server lists it.
class SecretRow {
  const SecretRow({
    required this.name,
    required this.scope,
    required this.env,
    required this.revoked,
    required this.allowPrint,
    required this.leases,
    this.description,
  });

  final String name;

  /// `crewmate` or `group`.
  final String scope;

  /// In the agent's environment (`mode: env`); otherwise leased.
  final bool env;
  final bool revoked;
  final bool allowPrint;

  /// Tasks that hold a lease on it now.
  final int leases;
  final String? description;
}

/// The rows of a `secrets` list; `null` when the server did not send one (a server from before leases).
List<SecretRow>? parseSecretRows(Object? list) {
  if (list is! List) return null;
  return [
    for (final s in list)
      if (s is Map && s['name'] is String)
        SecretRow(
          name: s['name'] as String,
          scope: s['scope'] == 'group' ? 'group' : 'crewmate',
          env: s['mode'] == 'env',
          revoked: s['revoked'] == true,
          allowPrint: s['allow_print'] == true,
          leases: s['leases'] is int ? s['leases'] as int : 0,
          description: s['description'] as String?,
        ),
  ];
}

/// What a crewmate sees: its own secrets and the ones it also gets from its group.
({List<SecretRow> own, List<SecretRow> inherited})? parseCrewmateSecretRows(
  Object? reply,
) {
  if (reply is! Map) return null;
  final own = parseSecretRows(reply['secrets']);
  if (own == null) return null;
  return (own: own, inherited: parseSecretRows(reply['inherited']) ?? const []);
}
