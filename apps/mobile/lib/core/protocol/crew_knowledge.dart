/// Organization memory (#699) as the phone reads it: the `knowledge_list` reply of a crew server. Tolerant like every
/// crew reader: a record without an id, text or a state this build knows is skipped, a mode it does not know reads as
/// `review` (the safe one), a key it does not know is ignored.
library;

/// The capability a crew server reports in `info.caps` when it has organization memory.
const knowledgeCap = 'crew_knowledge';

enum KnowledgeStatus { pending, active, retracted }

enum ScopeKind { crew, team, project, crewmate }

enum WriteMode { allow, review, deny }

/// Who wrote a record, as hostd saw it.
class KnowledgeSource {
  const KnowledgeSource({
    required this.kind,
    this.crewmate,
    this.task,
    this.previousCrewmate,
    this.hasPrevious = false,
  });

  /// `agent`, `owner` or `system`.
  final String kind;
  final String? crewmate;
  final String? task;

  /// The first author when the owner rewrote the text.
  final String? previousCrewmate;
  final bool hasPrevious;
}

class KnowledgeRecord {
  const KnowledgeRecord({
    required this.id,
    required this.scope,
    required this.text,
    required this.status,
    required this.confidence,
    required this.source,
    required this.expired,
    this.expires,
    this.taintSource,
    this.resetReason,
    this.conflicts = const [],
    this.supersededBy,
  });

  final String id;

  /// `crew`, `team:<id>`, `project:<url>` or `crewmate:<id>`.
  final String scope;
  final String text;
  final KnowledgeStatus status;
  final String confidence;
  final KnowledgeSource source;
  final bool expired;

  /// Unix seconds.
  final int? expires;

  /// Where the stranger's text came from, when a task that started from one wrote the record.
  final String? taintSource;

  /// Why hostd set a record back to pending (`writer_deleted`, `writer_moved`); null once the owner decided.
  final String? resetReason;

  /// Review item: texts of the records this one overlaps (said close to it in other words) that crewmates still read.
  final List<String> conflicts;

  /// The record that replaced this retracted one (its writer said so); null otherwise.
  final String? supersededBy;

  ScopeKind? get kind => scopeKindOf(scope);
}

class KnowledgeScope {
  const KnowledgeScope({required this.scope, required this.label});
  final String scope;

  /// The name of the group or crewmate, or the repository's URL; null for the crew.
  final String? label;
}

class KnowledgeList {
  const KnowledgeList({
    required this.records,
    required this.counts,
    required this.write,
    required this.ttlDays,
    required this.scopes,
    this.policyError,
  });

  final List<KnowledgeRecord> records;
  final Map<KnowledgeStatus, int> counts;
  final Map<ScopeKind, WriteMode> write;
  final int ttlDays;
  final List<KnowledgeScope> scopes;
  final String? policyError;

  List<KnowledgeRecord> inStatus(KnowledgeStatus s) => [
    for (final r in records)
      if (r.status == s) r,
  ];

  /// The name of the group, crewmate or repository `scope` resolves to; null for the crew or one that is gone.
  String? labelOf(String scope) {
    for (final s in scopes) {
      if (s.scope == scope) return s.label;
    }
    return null;
  }

  /// A `knowledge_list` reply; null for anything that is not one.
  static KnowledgeList? parse(Object? reply) {
    if (reply is! Map || reply['records'] is! List) return null;
    final counts = (reply['counts'] as Map?) ?? const {};
    final policy = (reply['policy'] as Map?) ?? const {};
    final write = (policy['write'] as Map?) ?? const {};
    WriteMode mode(Object? v) => switch (v) {
      'allow' => WriteMode.allow,
      'deny' => WriteMode.deny,
      _ => WriteMode.review,
    };
    return KnowledgeList(
      records: [for (final r in reply['records'] as List) ?_record(r)],
      counts: {
        for (final s in KnowledgeStatus.values)
          s: (counts[s.name] as num?)?.toInt() ?? 0,
      },
      write: {for (final k in ScopeKind.values) k: mode(write[k.name])},
      ttlDays: (policy['ttl_days'] as num?)?.toInt() ?? 90,
      policyError: policy['error'] as String?,
      scopes: [
        for (final s in (reply['scopes'] as List?) ?? const [])
          if (s is Map && s['scope'] is String)
            KnowledgeScope(
              scope: s['scope'] as String,
              label: s['label'] as String?,
            ),
      ],
    );
  }
}

ScopeKind? scopeKindOf(String scope) {
  final head = scope.split(':').first;
  for (final k in ScopeKind.values) {
    if (k.name == head) return k;
  }
  return null;
}

KnowledgeRecord? _record(Object? v) {
  if (v is! Map) return null;
  final id = v['id'];
  final text = v['text'];
  final scope = v['scope'];
  final status = KnowledgeStatus.values
      .where((s) => s.name == v['status'])
      .firstOrNull;
  if (id is! String || id.isEmpty || text is! String || scope is! String) {
    return null;
  }
  if (status == null) return null;
  final src = (v['source'] as Map?) ?? const {};
  final prev = src['previous'] as Map?;
  final taint = v['taint'] as Map?;
  // Why hostd set a pending record back to pending; once the owner decided there is nothing to say.
  final decided = v['decided'];
  final reason = decided is Map ? decided['reason'] : null;
  final reset =
      status == KnowledgeStatus.pending &&
          (reason == 'writer_deleted' || reason == 'writer_moved')
      ? reason as String
      : null;
  final others = v['conflicts'];
  final conflicts = others is List
      ? [
          for (final c in others)
            if (c is Map && c['id'] is String && c['text'] is String)
              c['text'] as String,
        ]
      : <String>[];
  final supersededBy =
      status == KnowledgeStatus.retracted &&
          decided is Map &&
          decided['reason'] == 'superseded' &&
          v['superseded_by'] is String
      ? v['superseded_by'] as String
      : null;
  return KnowledgeRecord(
    id: id,
    scope: scope,
    text: text,
    status: status,
    confidence: v['confidence'] as String? ?? 'medium',
    source: KnowledgeSource(
      kind: src['kind'] as String? ?? 'owner',
      crewmate: src['crewmate'] as String?,
      task: src['task'] as String?,
      previousCrewmate: prev?['crewmate'] as String?,
      hasPrevious: prev != null,
    ),
    expired: v['expired'] == true,
    expires: (v['expires'] as num?)?.toInt(),
    taintSource: taint == null
        ? null
        : (taint['source'] as String? ?? 'unknown'),
    resetReason: reset,
    conflicts: conflicts,
    supersededBy: supersededBy,
  );
}
