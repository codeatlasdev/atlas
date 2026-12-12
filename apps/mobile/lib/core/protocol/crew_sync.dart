/// `crew_sync` (hostd's `crew::sync`, R12 #709): what changed on a crew server after a cursor, for a phone that was away.
/// Pure: parsing the three answers and merging a delta into what the phone holds. Objects replace by id, so a page that
/// is delivered twice (the cursor is read before the data) changes nothing the second time. The contract tests read the
/// fixtures hostd's own serializer wrote (`test/fixtures/crew_sync_*.json`).
library;

/// The capability a crew server reports in `info.caps` when it answers `crew_sync`, and the name a client asks for with
/// `push_wants` to be pushed a numbered, slimmer `crewmate_task` and `crew_resync`.
const syncCap = 'crew_sync';

sealed class SyncReply {
  const SyncReply(this.cursor);

  /// The cursor of this answer: what the phone holds is current as of it.
  final String cursor;

  /// The answer in [j], or null when it is not one (a state a newer hostd has, or no cursor).
  static SyncReply? tryParse(Object? j) {
    if (j is! Map) return null;
    final cursor = j['cursor'];
    if (cursor is! String) return null;
    switch (j['state']) {
      case 'unchanged':
        return SyncUnchanged(cursor);
      case 'snapshot':
        return SyncSnapshot(cursor, j['reason'] as String? ?? '');
      case 'delta':
        final crew = j['crew'];
        return SyncDelta(
          cursor,
          crewmates: _maps(j['crewmates']),
          removed: _strings(j['removed']),
          tasks: _maps(j['tasks']),
          tasksChanged: _strings(j['tasks_changed']),
          groups: _strings(j['groups']),
          paused: crew is Map && crew['paused'] is bool
              ? crew['paused'] as bool
              : null,
          more: j['more'] == true,
        );
    }
    return null;
  }

  static List<Map<String, dynamic>> _maps(Object? v) => [
    for (final x in (v as List?) ?? const [])
      if (x is Map) x.cast<String, dynamic>(),
  ];
  static List<String> _strings(Object? v) => [
    for (final x in (v as List?) ?? const [])
      if (x is String) x,
  ];
}

/// Nothing changed after the cursor.
class SyncUnchanged extends SyncReply {
  const SyncUnchanged(super.cursor);
}

/// Read everything as before, and keep [cursor]. [reason]: `first`, `epoch` (a restart), `floor` (too old).
class SyncSnapshot extends SyncReply {
  const SyncSnapshot(super.cursor, this.reason);
  final String reason;
}

/// What changed: the changed crewmate rows as `crewmate_list` makes them, ids gone, the changed tasks of the watched
/// crewmates whole (`{crewmate_id, task}`), the crewmates whose other tasks changed, group ids, the kill switch when it
/// changed. [more]: ask again from [cursor].
class SyncDelta extends SyncReply {
  const SyncDelta(
    super.cursor, {
    required this.crewmates,
    required this.removed,
    required this.tasks,
    required this.tasksChanged,
    required this.groups,
    required this.paused,
    required this.more,
  });

  final List<Map<String, dynamic>> crewmates;
  final List<String> removed;
  final List<Map<String, dynamic>> tasks;
  final List<String> tasksChanged;
  final List<String> groups;
  final bool? paused;
  final bool more;
}

/// [held] with the [changed] ones replaced (or added at the end) and the [removed] ids gone.
List<T> mergeById<T>(
  List<T> held,
  List<T> changed,
  String Function(T) idOf, [
  Iterable<String> removed = const [],
]) {
  final gone = removed.toSet();
  final byId = {for (final c in changed) idOf(c): c};
  final out = [
    for (final h in held)
      if (!gone.contains(idOf(h))) byId[idOf(h)] ?? h,
  ];
  final known = {for (final h in held) idOf(h)};
  for (final c in changed) {
    if (!known.contains(idOf(c)) && !gone.contains(idOf(c))) out.add(c);
  }
  return out;
}

/// [held] tasks (newest first, by creation) with the [changed] ones replaced, or inserted where their creation puts
/// them.
List<T> mergeTasks<T>(
  List<T> held,
  List<T> changed,
  String Function(T) idOf,
  int Function(T) tsOf,
) {
  final out = [...held];
  for (final t in changed) {
    final i = out.indexWhere((x) => idOf(x) == idOf(t));
    if (i >= 0) {
      out[i] = t;
      continue;
    }
    final at = out.indexWhere((x) => tsOf(x) < tsOf(t));
    if (at < 0) {
      out.add(t);
    } else {
      out.insert(at, t);
    }
  }
  return out;
}
