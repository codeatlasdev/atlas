/// Who wrote a message and who answered a card on a crew shared by several people (#1316), as hostd records it
/// (`crew::author`).
///
/// The contract with #1317 (people outside the crew through an app): a user message and a task carry
/// `author: {kind: "member" | "end_user", id, name, via?}`. A member's `id` is the member's id (`owner` for the owner); an
/// end user's is the id the app gave them, `name` how the app names them, `via` the app. hostd fills `member` today; the
/// thread already draws an `end_user` as "Eduardo (via Koatla)".
library;

enum AuthorKind { member, endUser }

AuthorKind _kind(Object? v) =>
    v == 'end_user' ? AuthorKind.endUser : AuthorKind.member;

String? _via(Object? v) => v is String && v.isNotEmpty ? v : null;

/// The person behind a message.
class CrewAuthor {
  const CrewAuthor({
    required this.kind,
    required this.id,
    required this.name,
    this.via,
  });

  final AuthorKind kind;
  final String id;
  final String name;

  /// The app an end user came through (`Koatla`); never set for a member.
  final String? via;

  /// An `author` as hostd writes it; null for anything that is not one (a name is required).
  static CrewAuthor? tryParse(Object? raw) {
    if (raw is! Map) return null;
    final id = raw['id'];
    final name = raw['name'];
    if (id is! String || name is! String || name.isEmpty) return null;
    return CrewAuthor(
      kind: _kind(raw['kind']),
      id: id,
      name: name,
      via: _via(raw['via']),
    );
  }
}

/// Where a person answered from.
enum AnswerDevice {
  desktop,
  phone,
  telegram;

  static AnswerDevice? tryParse(Object? v) =>
      AnswerDevice.values.where((d) => d.name == v).firstOrNull;
}

/// Who answered a card, a question or a held call, and when (unix seconds) and from where.
class CrewAnswerer {
  const CrewAnswerer({
    required this.member,
    required this.name,
    required this.at,
    this.device,
    this.kind = AuthorKind.member,
    this.via,
  });

  /// The member's id (an end user's own id when [kind] says so).
  final String member;
  final String name;
  final int at;
  final AnswerDevice? device;
  final AuthorKind kind;
  final String? via;

  /// An `answered_by` (or `answer_by`) as hostd writes it; null when nobody is named.
  static CrewAnswerer? tryParse(Object? raw) {
    if (raw is! Map) return null;
    final member = raw['member'];
    final name = raw['name'];
    if (member is! String || name is! String || name.isEmpty) return null;
    return CrewAnswerer(
      member: member,
      name: name,
      at: (raw['at'] as num?)?.toInt() ?? 0,
      device: AnswerDevice.tryParse(raw['device']),
      kind: _kind(raw['kind']),
      via: _via(raw['via']),
    );
  }

  CrewAuthor get asAuthor =>
      CrewAuthor(kind: kind, id: member, name: name, via: via);
}
