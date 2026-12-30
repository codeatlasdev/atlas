/// The crew server's GitHub login (`crew_github_status` / `crew_github_login`).
library;

/// GitHub status on a crew server (`crew_github_status`).
class CrewGithubStatus {
  const CrewGithubStatus({
    required this.installed,
    required this.login,
    this.viaApp = false,
  });

  final bool installed;
  final String? login;

  /// Connected through the server's GitHub App alone: [login] is its bot, and there is nothing to sign out of.
  final bool viaApp;

  factory CrewGithubStatus.fromJson(Map<String, dynamic> j) {
    final login = j['login'] as String?;
    final app = j['app'] as String?;
    return CrewGithubStatus(
      installed: j['installed'] as bool? ?? false,
      login: login ?? (app == null ? null : '$app[bot]'),
      viaApp: login == null && app != null,
    );
  }
}

/// Active device-flow login for a crew server (`crew_github_login_start`).
class CrewGithubLogin {
  const CrewGithubLogin({
    required this.userCode,
    required this.verificationUri,
  });

  final String userCode;
  final String verificationUri;

  factory CrewGithubLogin.fromJson(Map<String, dynamic> j) => CrewGithubLogin(
    userCode: j['user_code'] as String? ?? '',
    verificationUri: j['verification_uri'] as String? ?? '',
  );
}
