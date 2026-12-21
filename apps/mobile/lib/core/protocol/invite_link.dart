/// What an invite link carries (#1313): the crew server to reach and the token that proves the invitation.
library;

import 'package:atlas_mobile/core/protocol/models.dart';

/// `atlas://crew/join?node=…&invite=…[&addr=…]*[&relay=…][&name=…][&v=N]`, or the same query behind the `#` of the join
/// page (`https://atlas.codeatlas.com.br/join#…`): the link hostd writes (`invites::links`).
class InviteLink {
  const InviteLink({
    required this.nodeId,
    required this.token,
    this.name = '',
    this.addrs = const [],
    this.relay,
    this.version = 1,
  });

  /// The version of the link this build reads; a higher one needs a newer app.
  static const supportedVersion = 1;

  final String nodeId;
  final String token;

  /// The server's own name for itself.
  final String name;
  final List<String> addrs;
  final String? relay;
  final int version;

  bool get needsNewerApp => version > supportedVersion;

  /// The crew server as the phone stores it once joined.
  MacDevice device([String? serverName]) => MacDevice(
    nodeId: nodeId,
    name: (serverName != null && serverName.isNotEmpty) ? serverName : name,
    addrs: addrs,
    relay: relay,
  );

  static final _scheme = RegExp(
    r'^atlas://crew/join(?=[?/#]|$)',
    caseSensitive: false,
  );

  /// Whether [text] is an invite link: what the scanner and a paste ask before choosing between joining and pairing.
  static bool looksLike(String text) {
    final t = text.trim();
    if (_scheme.hasMatch(t)) return true;
    final h = t.indexOf('#');
    return h > 0 &&
        t.substring(0, h).endsWith('/join') &&
        t.contains('invite=');
  }

  static final _inText = RegExp(
    r'(?:atlas://crew/join|https?://\S*?/join#)\S*',
    caseSensitive: false,
  );

  /// The invite link inside [text] (the whole message it was shared in, as copied from a chat), or null. What ends a
  /// sentence after it is not part of it.
  static String? find(String text) {
    for (final m in _inText.allMatches(text)) {
      final link = m.group(0)!.replaceFirst(RegExp(r'[.,;:!?)\]]+$'), '');
      if (looksLike(link)) return link;
    }
    return null;
  }

  /// Throws a [FormatException] saying what is missing.
  static InviteLink parse(String text) {
    final t = text.trim();
    final String query;
    if (_scheme.hasMatch(t)) {
      final q = t.indexOf('?');
      query = q < 0 ? '' : t.substring(q + 1).split('#').first;
    } else if (looksLike(t)) {
      query = t.substring(t.indexOf('#') + 1);
    } else {
      throw const FormatException('not an invite link');
    }
    final p = Uri(query: query).queryParametersAll;
    String? one(String k) => p[k]?.firstOrNull;
    final node = one('node');
    final token = one('invite');
    if (node == null || node.isEmpty) {
      throw const FormatException('the link has no server id');
    }
    if (token == null || token.isEmpty) {
      throw const FormatException('the link has no invite');
    }
    return InviteLink(
      nodeId: node,
      token: token,
      name: one('name') ?? '',
      addrs: p['addr'] ?? const [],
      relay: one('relay'),
      version: int.tryParse(one('v') ?? '') ?? 1,
    );
  }
}
