/// `crew_toolchain_status`: the Rust toolchains of a crew server's shared home and what its projects pin that it lacks
/// (#990). The phone only reads it (`read` scope): installing is the owner's, from a computer
/// (`atlas crew toolchain sync`). The shape is hostd's: `test/crew_toolchain_contract_test.dart` reads its real reply as a
/// fixture (`testdata/crew/crew_toolchain.json`). Plain Dart.
library;

/// One distinct pin (`rust-toolchain.toml`) of the crew's projects, and whether the shared home meets it.
class ToolchainPin {
  const ToolchainPin({
    required this.channel,
    required this.met,
    required this.missingChannel,
    required this.missingParts,
  });

  final String channel;
  final bool met;

  /// The channel itself is not installed.
  final bool missingChannel;

  /// The components and targets that are missing, in the order hostd lists them (components, then targets).
  final List<String> missingParts;

  factory ToolchainPin.fromJson(Map<String, dynamic> j) {
    List<String> names(Object? v) => v is List
        ? [
            for (final x in v)
              if (x is String) x,
          ]
        : const [];
    final missing = j['missing'] is Map
        ? (j['missing'] as Map).cast<String, dynamic>()
        : const <String, dynamic>{};
    return ToolchainPin(
      channel: j['channel'] as String? ?? '',
      met: j['met'] == true,
      missingChannel: missing['toolchain'] == true,
      missingParts: [
        ...names(missing['components']),
        ...names(missing['targets']),
      ],
    );
  }
}

class CrewToolchain {
  const CrewToolchain({
    required this.isolated,
    required this.toolchains,
    required this.projects,
  });

  /// False on a server whose crewmates are not their own Linux users: there is no shared home to show.
  final bool isolated;

  /// The installed toolchains (`1.100.0-x86_64-unknown-linux-gnu`).
  final List<String> toolchains;
  final List<ToolchainPin> projects;

  /// An older hostd, or one that could not answer: nothing is shown, never a guess.
  static const unavailable = CrewToolchain(
    isolated: false,
    toolchains: [],
    projects: [],
  );

  factory CrewToolchain.fromJson(Map<String, dynamic> j) => CrewToolchain(
    isolated: j['isolated'] == true,
    toolchains: [
      for (final t in (j['toolchains'] as List? ?? const []))
        if (t is Map && t['name'] is String) t['name'] as String,
    ],
    projects: [
      for (final p in (j['projects'] as List? ?? const []))
        if (p is Map && p['channel'] is String)
          ToolchainPin.fromJson(p.cast<String, dynamic>()),
    ],
  );
}
