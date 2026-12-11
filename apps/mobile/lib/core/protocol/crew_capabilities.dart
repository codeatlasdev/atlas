/// What a crewmate may use (#704): `capability_list` with a crewmate, and the one write a phone may make,
/// `crewmate_capability_set` on that crewmate's own grants. Definitions of external MCP servers and grants at the crew,
/// a repository or a team are the owner's, on the computer: hostd refuses them from a phone.
library;

/// `info.caps` has it when the commands below exist.
const capabilitiesCap = 'crew_capabilities';

/// A scope of grants: `crew`, `project`, `team` or `crewmate`.
typedef GrantScope = String;

/// One tool of hostd's own MCP server, as one crewmate has it.
class ToolView {
  const ToolView({
    required this.name,
    required this.core,
    required this.granted,
    this.code,
    this.scope,
    this.reason,
  });

  final String name;

  /// `approve`, `ask_user` and `my_capabilities` cannot be revoked.
  final bool core;
  final bool granted;

  /// Why it is off: `revoked` or `unreadable`.
  final String? code;

  /// The scope that decided: the narrowest `allow`, or the `deny`.
  final GrantScope? scope;
  final String? reason;

  /// A switch cannot turn it on here: core, unreadable, or refused by a scope wider than the crewmate's own.
  bool get locked =>
      core ||
      code == 'unreadable' ||
      (!granted && scope != null && scope != 'crewmate');

  factory ToolView.fromJson(Map<String, dynamic> j) => ToolView(
    name: j['name'] as String? ?? '',
    core: j['core'] == true,
    granted: j['granted'] == true,
    code: j['code'] as String?,
    scope: j['scope'] as String?,
    reason: j['reason'] as String?,
  );
}

/// A tool of an external server and what the owner says it does.
class ExternalTool {
  const ExternalTool({required this.name, required this.readOnly});
  final String name;
  final bool readOnly;
}

/// One registered external MCP server, as one crewmate has it.
/// A secret a server needs and whether the crewmate can lease it now.
class ServerSecret {
  const ServerSecret({required this.name, required this.available});

  final String name;
  final bool available;
}

class ServerView {
  const ServerView({
    required this.name,
    required this.label,
    required this.granted,
    required this.rendered,
    required this.tools,
    this.secrets = const [],
    this.code,
    this.scope,
  });

  final String name;
  final String label;
  final bool granted;

  /// Handed to the engine at the next turn.
  final bool rendered;

  /// `not_granted`, `revoked`, `unreadable`, `definition`, `engine` or `secret`.
  final String? code;
  final GrantScope? scope;
  final List<ExternalTool> tools;

  /// The secrets the server needs, by name (never a value), and whether this crewmate can lease each one now.
  final List<ServerSecret> secrets;

  /// The names of the secrets this crewmate cannot lease.
  List<String> get missingSecrets => [
    for (final x in secrets)
      if (!x.available) x.name,
  ];

  bool get locked =>
      code == 'unreadable' ||
      (!granted && scope != null && scope != 'crewmate');

  factory ServerView.fromJson(Map<String, dynamic> j) => ServerView(
    name: j['name'] as String? ?? '',
    label: j['label'] as String? ?? j['name'] as String? ?? '',
    granted: j['granted'] == true,
    rendered: j['rendered'] == true,
    code: j['code'] as String?,
    scope: j['scope'] as String?,
    secrets: [
      for (final x in (j['secrets'] as List?) ?? const [])
        ServerSecret(
          name: (x as Map)['name'] as String? ?? '',
          available: x['available'] == true,
        ),
    ],
    tools: [
      for (final t in (j['tools'] as List?) ?? const [])
        ExternalTool(
          name: (t as Map)['name'] as String? ?? '',
          readOnly: t['class'] == 'read',
        ),
    ],
  );
}

/// What one crewmate has: every tool of hostd's own server and every registered server.
class CrewmateCapabilities {
  const CrewmateCapabilities({
    required this.engine,
    required this.engineSupportsServers,
    required this.tools,
    required this.servers,
  });

  final String engine;
  final bool engineSupportsServers;
  final List<ToolView> tools;
  final List<ServerView> servers;

  /// The `effective` of a `capability_list` reply made for a crewmate; `null` when it carries none.
  static CrewmateCapabilities? fromList(Map<String, dynamic> reply) {
    final e = (reply['effective'] as Map?)?.cast<String, dynamic>();
    if (e == null) return null;
    final core = {
      for (final b in (reply['builtin'] as List?) ?? const [])
        if ((b as Map)['core'] == true) b['name'] as String? ?? '',
    };
    return CrewmateCapabilities(
      engine: e['engine'] as String? ?? '',
      engineSupportsServers: e['engine_supports_servers'] == true,
      tools: [
        for (final t in (e['tools'] as List?) ?? const [])
          ToolView.fromJson({
            ...(t as Map).cast<String, dynamic>(),
            'core': core.contains(t['name']),
          }),
      ],
      servers: [
        for (final s in (e['servers'] as List?) ?? const [])
          ServerView.fromJson((s as Map).cast<String, dynamic>()),
      ],
    );
  }
}

/// The arguments of `crewmate_capability_set` for a switch of one tool of hostd's own server: off is a deny entry in the
/// crewmate's file, on removes it. The same entries the desktop writes, so either client undoes the other's switch.
Map<String, dynamic> toolEdit(String id, String tool, {required bool on}) => {
  'id': id,
  if (on)
    'remove': ['tool:$tool']
  else
    'set': [
      {
        'id': 'tool:$tool',
        'effect': 'deny',
        'tools': [tool],
      },
    ],
};

/// The arguments for a switch of one external server: on is an allow entry (and drops the deny), off the other way.
Map<String, dynamic> serverEdit(String id, String server, {required bool on}) =>
    {
      'id': id,
      'set': [
        {
          'id': on ? 'allow:$server' : 'deny:$server',
          'effect': on ? 'allow' : 'deny',
          'server': server,
        },
      ],
      'remove': [on ? 'deny:$server' : 'allow:$server'],
    };
