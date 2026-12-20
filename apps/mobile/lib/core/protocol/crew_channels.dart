/// Channels per person on a crew server (#1315): the escalation of unanswered cards, a member's own quiet hours and what
/// a member follows. The shapes are hostd's (`crew_policy_get` of the crew scope, `member_list`, `member_prefs`,
/// `member_prefs_set`); `info.caps` has [channelsCap] when they exist. Plain Dart.
library;

const channelsCap = 'crew_channels';

/// `notify.escalation` of the crew policy, with the people it names. A phone reads it; changing it is the owner's, on the
/// computer (hostd refuses `crew_policy_set` from a phone).
class Escalation {
  const Escalation({
    required this.afterMin,
    required this.order,
    this.orderKnown = true,
  });

  /// Minutes a card waits for one person before it goes on.
  final int afterMin;

  /// The people asked, in order; the owner is always asked last.
  final List<EscalationPerson> order;

  /// False when the people could not be named (a server from before #1357 lets only the owner read `member_list`): the order is then empty, not a
  /// list of ids.
  final bool orderKnown;

  /// From the `crew_policy_get` (crew scope) and `member_list` replies; null when the policy has no escalation (or one
  /// this phone cannot read). [members] null: the reader may not list the people. A person who is not in the list any more
  /// is not asked (hostd passes over them), so they are not shown.
  static Escalation? fromReplies(
    Map<String, dynamic> policy,
    Map<String, dynamic>? members,
  ) {
    final notify = policy['notify'];
    final e = notify is Map ? notify['escalation'] : null;
    if (e is! Map || e['after_min'] is! num) return null;
    final byId = <String, EscalationPerson>{
      for (final m in (members?['members'] as List? ?? const []))
        if (m is Map && m['id'] is String)
          m['id'] as String: EscalationPerson(
            name: m['name'] as String? ?? m['id'] as String,
            reachable: _reached(m['channels']),
          ),
    };
    return Escalation(
      afterMin: (e['after_min'] as num).toInt(),
      orderKnown: members != null,
      order: [
        for (final id in (e['order'] as List? ?? const []))
          if (id is String && byId[id] != null) byId[id]!,
      ],
    );
  }
}

/// A person in an escalation order.
class EscalationPerson {
  const EscalationPerson({required this.name, required this.reachable});
  final String name;

  /// A Telegram chat or a phone tells them things. Without one the escalation passes over them (their cards stay in
  /// Needs you).
  final bool reachable;
}

bool _reached(Object? channels) {
  if (channels is! Map) return false;
  num n(Object? v) => v is num ? v : 0;
  return n(channels['telegram']) > 0 || n(channels['push']) > 0;
}

/// A member's own quiet hours: results are held between [from] and [to] (`HH:MM`), sent when they end.
class QuietHours {
  const QuietHours({required this.from, required this.to, this.tz});
  final String from;
  final String to;
  final String? tz;

  /// What a member gets when they turn quiet hours on.
  static const defaults = QuietHours(from: '22:00', to: '07:00');

  QuietHours copyWith({String? from, String? to}) =>
      QuietHours(from: from ?? this.from, to: to ?? this.to, tz: tz);

  Map<String, dynamic> toJson() => {'from': from, 'to': to, 'tz': ?tz};
}

/// `member_prefs`: what the caller hears and follows.
class MemberPrefs {
  const MemberPrefs({
    required this.owner,
    required this.notify,
    required this.follows,
  });

  /// The owner's settings are the server's: there is nothing personal to show or change.
  final bool owner;

  /// The member's own `notify`, kept whole so a write puts back what this phone does not edit.
  final Map<String, dynamic> notify;
  final List<String> follows;

  QuietHours? get quiet {
    final q = notify['quiet_hours'];
    if (q is! Map || q['from'] is! String || q['to'] is! String) return null;
    return QuietHours(
      from: q['from'] as String,
      to: q['to'] as String,
      tz: q['tz'] as String?,
    );
  }

  bool isFollowing(String key) => follows.contains(key);

  /// `follows` with [key] added or taken off.
  List<String> toggled(String key) => isFollowing(key)
      ? [
          for (final f in follows)
            if (f != key) f,
        ]
      : [...follows, key];

  /// `notify` with quiet hours set (`null` takes them off); every other field, and the `hold` of the hours, as it was.
  Map<String, dynamic> notifyWith(QuietHours? quiet) {
    final rest = {...notify}..remove('quiet_hours');
    if (quiet == null) return rest;
    final was = notify['quiet_hours'];
    return {
      ...rest,
      'quiet_hours': {
        if (was is Map) ...was.cast<String, dynamic>(),
        ...quiet.toJson(),
      },
    };
  }

  factory MemberPrefs.fromJson(Map<String, dynamic> j) => MemberPrefs(
    owner: j['owner'] != false,
    notify: j['notify'] is Map
        ? (j['notify'] as Map).cast<String, dynamic>()
        : const {},
    follows: [
      for (final f in (j['follows'] as List? ?? const []))
        if (f is String) f,
    ],
  );
}
