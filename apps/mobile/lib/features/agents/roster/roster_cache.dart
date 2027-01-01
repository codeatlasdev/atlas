import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path_provider/path_provider.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/agents/roster/roster.dart';

/// Where the rows are kept; null when there is nowhere (they then live as long as the app).
final rosterDirProvider = FutureProvider<Directory?>((ref) async {
  try {
    final base = await getApplicationSupportDirectory();
    return Directory('${base.path}/roster')..createSync(recursive: true);
  } on Object {
    return null;
  }
});

/// The last rows of each computer: on screen before it answers, and while it is away.
final rosterCacheProvider = Provider<RosterCache>(
  (ref) => RosterCache(ref.read(rosterDirProvider.future)),
);

/// Done once what was kept has been read.
final rosterLoadedProvider = FutureProvider<void>(
  (ref) => ref.read(rosterCacheProvider).load(),
);

class RosterCache {
  RosterCache(this._dir);
  final Future<Directory?> _dir;

  final _memory = <String, ComputerAgents>{};

  /// What each file holds, as written.
  final _kept = <String, String>{};
  Future<void> _writes = Future.value();

  Future<void> load() async {
    final dir = await _dir;
    if (dir == null) return;
    await for (final f in dir.list()) {
      if (f is! File || !f.path.endsWith('.json')) continue;
      final node = f.uri.pathSegments.last.replaceFirst('.json', '');
      _kept[node] = await f.readAsString();
    }
  }

  /// The rows kept of [device]; null when there are none.
  ComputerAgents? of(MacDevice device) {
    final held = _memory[device.nodeId];
    if (held != null) return held;
    final text = _kept[device.nodeId];
    if (text == null) return null;
    try {
      final j = jsonDecode(text) as Map<String, dynamic>;
      return _memory[device.nodeId] = ComputerAgents(
        device,
        readAt: DateTime.fromMillisecondsSinceEpoch(j['read_at'] as int),
        rows: [
          for (final r in j['rows'] as List)
            AgentRow.fromJson(device, (r as Map).cast()),
        ],
      );
    } on Object {
      // Written by another version of the app: read again from the computer.
      _kept.remove(device.nodeId);
      return null;
    }
  }

  void put(ComputerAgents list) {
    final node = list.device.nodeId;
    _memory[node] = list;
    final rows = jsonEncode([for (final r in list.rows) r.toJson()]);
    // The time alone is not worth a write.
    if (_kept[node]?.endsWith('"rows":$rows}') ?? false) return;
    final text =
        '{"read_at":${list.readAt?.millisecondsSinceEpoch ?? 0},"rows":$rows}';
    _kept[node] = text;
    _file(node, (f) async {
      final tmp = await File('${f.path}.tmp').writeAsString(text);
      await tmp.rename(f.path);
    });
  }

  /// The computer was unpaired: nothing of it stays.
  Future<void> forget(String node) {
    _memory.remove(node);
    _kept.remove(node);
    return _file(node, (f) async {
      if (await f.exists()) await f.delete();
    });
  }

  /// One write at a time, in order.
  Future<void> _file(String node, Future<void> Function(File) write) =>
      _writes = _writes.then((_) async {
        final dir = await _dir;
        if (dir == null) return;
        try {
          await write(File('${dir.path}/$node.json'));
        } on FileSystemException {
          // A full or missing disk: the rows still show while the app lives.
        }
      });
}
