/// What the person wrote and the computer has not taken yet, and what they are still writing. Both are kept on
/// disk, so they survive leaving the screen and the app being killed.
///
/// One message is one [Outgoing] with one id for every attempt: hostd takes a repeat of `chat_send`
/// (`client_id`), `agent_send` and `crewmate_task` (`command_id`) once, so a reply lost with the link is safe to
/// send again. A message the link could not carry waits and goes when the computer answers again; one the
/// computer refused stays with the reason, to be retried, edited or thrown away.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path_provider/path_provider.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/image_rules.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/crew_updating.dart';

/// Where a message goes.
enum TargetKind { chat, terminal, crew }

/// One conversation of one computer.
typedef ChatKey = ({TargetKind kind, String node, String id});

/// A picture or a file of a message: a copy of it kept beside the outbox until the computer has it.
class Attachment {
  Attachment({
    required this.name,
    required this.mime,
    required this.size,
    required this.image,
    this.path,
    this.memory,
    this.remote,
  });

  final String name;
  final String mime;
  final int size;

  /// A picture the engine is shown (else a file it reads).
  final bool image;

  /// The copy on disk; null when there is no disk to keep it on ([memory] then).
  String? path;
  Uint8List? memory;

  /// What the computer called it once it arrived (a picture's hash, a file's path): not sent twice.
  String? remote;

  /// The bytes from [from], at most [length].
  Uint8List read(int from, int length) {
    final held = memory;
    if (held != null) {
      return Uint8List.sublistView(held, from, min(held.length, from + length));
    }
    final file = File(path!).openSync();
    try {
      file.setPositionSync(from);
      return file.readSync(length);
    } finally {
      file.closeSync();
    }
  }

  Uint8List get bytes => read(0, size);

  Map<String, Object?> toJson() => {
    'name': name,
    'mime': mime,
    'size': size,
    'image': image,
    // Its name only: iOS moves the app's folder on every update.
    'file': path?.split('/').last,
    'remote': remote,
  };

  /// [dir]: where the outbox keeps its copies now.
  static Attachment? fromJson(Map<String, dynamic> j, Directory dir) {
    final file = j['file'] as String?;
    if (file == null) return null;
    final path = '${dir.path}/$file';
    return Attachment(
      name: j['name'] as String? ?? '',
      mime: j['mime'] as String? ?? '',
      size: (j['size'] as num?)?.toInt() ?? 0,
      image: j['image'] == true,
      path: path,
      remote: j['remote'] as String?,
    );
  }
}

enum SendState {
  /// On its way to the computer.
  sending,

  /// The computer cannot be reached: it goes when it answers again.
  waiting,

  /// The computer refused it: [Outgoing.refusal] says why.
  failed,
}

class Outgoing {
  Outgoing({
    required this.id,
    required this.to,
    required this.text,
    this.files = const [],
    this.steer = false,
    this.helper,
    this.dictated = false,
    this.readOnly = false,
    this.state = SendState.sending,
    this.refusal,
    this.at = 0,
  });

  /// The `client_id` / `command_id` of every attempt.
  final String id;
  final ChatKey to;
  String text;
  final List<Attachment> files;
  final bool steer;

  /// Said to one helper of the chat (`chat_tell`).
  final String? helper;
  final bool dictated;
  final bool readOnly;
  SendState state;

  /// How much of its attachments the computer has, while they go up.
  double? progress;
  HostRefusal? refusal;
  final int at;

  Map<String, Object?> toJson() => {
    'id': id,
    'kind': to.kind.name,
    'node': to.node,
    'target': to.id,
    'text': text,
    'files': [for (final f in files) f.toJson()],
    'steer': steer,
    'helper': helper,
    'dictated': dictated,
    'read_only': readOnly,
    'failed': state == SendState.failed
        ? {'text': refusal?.text, 'code': refusal?.code}
        : null,
    'at': at,
  };

  static Outgoing fromJson(Map<String, dynamic> j, Directory dir) {
    final failed = j['failed'] as Map?;
    return Outgoing(
      id: j['id'] as String,
      to: (
        kind: TargetKind.values.byName(j['kind'] as String),
        node: j['node'] as String,
        id: j['target'] as String,
      ),
      text: j['text'] as String? ?? '',
      files: [
        for (final f in (j['files'] as List?) ?? const [])
          // A copy that is gone stays listed: the send then fails and says so, it never goes without it.
          ?Attachment.fromJson((f as Map).cast(), dir),
      ],
      steer: j['steer'] == true,
      helper: j['helper'] as String?,
      dictated: j['dictated'] == true,
      readOnly: j['read_only'] == true,
      state: failed == null ? SendState.waiting : SendState.failed,
      refusal: failed == null
          ? null
          : HostRefusal.fromReply({
              'error': failed['text'],
              'code': failed['code'],
            }, computer: true),
      at: (j['at'] as num?)?.toInt() ?? 0,
    );
  }
}

/// What is typed and not sent, and its attachments.
class Draft {
  Draft({this.text = '', List<Attachment>? files}) : files = files ?? [];
  String text;
  final List<Attachment> files;
  bool get isEmpty => text.trim().isEmpty && files.isEmpty;
}

/// Where the outbox is kept; null when there is nowhere (the messages then live as long as the app).
final outboxDirProvider = FutureProvider<Directory?>((ref) async {
  try {
    final base = await getApplicationSupportDirectory();
    return Directory('${base.path}/outbox')..createSync(recursive: true);
  } on Object {
    return null;
  }
});

final _random = Random.secure();

String newClientId() => [
  for (var i = 0; i < 16; i++)
    _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
].join();

/// How long a message waits before it is tried again on a link that stayed up but did not answer.
const resendAfter = Duration(seconds: 5);

/// Every unsent message of every computer, oldest first.
final outboxProvider = NotifierProvider<Outbox, List<Outgoing>>(Outbox.new);

class Outbox extends Notifier<List<Outgoing>> {
  Directory? _dir;
  Future<void>? _loaded;
  final _drafts = <String, Draft>{};
  final _devices = <String, MacDevice>{};
  final _links = <String, ProviderSubscription<AsyncValue<Multiplexer?>>>{};
  final _busy = <String>{};
  final _timers = <String, Timer>{};
  final _taken = StreamController<Outgoing>.broadcast();

  /// A message the computer took: whoever shows that conversation reads it again.
  Stream<Outgoing> get taken => _taken.stream;

  /// Done once what was on disk is read.
  Future<void> get ready => _loaded ??= _load();

  @override
  List<Outgoing> build() {
    ref.onDispose(() {
      for (final t in _timers.values) {
        t.cancel();
      }
      _taken.close();
    });
    Future.microtask(() => ready);
    return const [];
  }

  static String _name(ChatKey k) => '${k.kind.name}/${k.node}/${k.id}';

  Future<void> _load() async {
    _dir = await ref.read(outboxDirProvider.future);
    final index = _dir == null ? null : File('${_dir!.path}/index.json');
    if (index == null || !index.existsSync()) return;
    try {
      final j = jsonDecode(index.readAsStringSync()) as Map<String, dynamic>;
      for (final e in (j['drafts'] as Map? ?? const {}).entries) {
        final d = (e.value as Map).cast<String, dynamic>();
        _drafts['${e.key}'] = Draft(
          text: d['text'] as String? ?? '',
          files: [
            for (final f in (d['files'] as List?) ?? const [])
              if (Attachment.fromJson((f as Map).cast(), _dir!) case final a?
                  when File(a.path!).existsSync())
                a,
          ],
        );
      }
      state = [
        for (final o in (j['messages'] as List?) ?? const [])
          Outgoing.fromJson((o as Map).cast(), _dir!),
      ];
    } on Object {
      // A file this build cannot read is left where it is; nothing is overwritten until something is written.
      return;
    }
    if (state.isEmpty) return;
    // The paired computers, and the crew servers behind them once those answer.
    ref.listen(crewDevicesProvider, fireImmediately: true, (_, next) {
      for (final d in [...?next.value, demoDevice]) {
        if (_devices.containsKey(d.nodeId) ||
            !state.any((o) => o.to.node == d.nodeId)) {
          continue;
        }
        _watch(d);
        Future.microtask(() => _pump(d.nodeId));
      }
    });
  }

  void _save() {
    final dir = _dir;
    if (dir == null) return;
    final tmp = File('${dir.path}/index.tmp');
    tmp.writeAsStringSync(
      jsonEncode({
        'drafts': {
          for (final e in _drafts.entries)
            e.key: {
              'text': e.value.text,
              'files': [for (final f in e.value.files) f.toJson()],
            },
        },
        'messages': [for (final o in state) o.toJson()],
      }),
    );
    tmp.renameSync('${dir.path}/index.json');
  }

  /// [bytes] (or the file at [from]) kept beside the outbox, so it is still there after the app is killed.
  Attachment keep({
    required String name,
    required String mime,
    required bool image,
    Uint8List? bytes,
    String? from,
  }) {
    final dir = _dir;
    final size = bytes?.length ?? File(from!).lengthSync();
    if (dir == null) {
      return Attachment(
        name: name,
        mime: mime,
        size: size,
        image: image,
        memory: bytes ?? File(from!).readAsBytesSync(),
      );
    }
    final path = '${dir.path}/${newClientId()}';
    bytes != null
        ? File(path).writeAsBytesSync(bytes)
        : File(from!).copySync(path);
    return Attachment(
      name: name,
      mime: mime,
      size: size,
      image: image,
      path: path,
    );
  }

  void forget(Attachment a) {
    final path = a.path;
    if (path != null && File(path).existsSync()) File(path).deleteSync();
  }

  Draft draft(ChatKey key) => _drafts[_name(key)] ?? Draft();

  void saveDraft(ChatKey key, Draft draft) {
    if (draft.isEmpty) {
      if (_drafts.remove(_name(key)) == null) return;
    } else {
      _drafts[_name(key)] = draft;
    }
    _save();
  }

  /// Takes [message] in charge: kept first, then sent.
  Future<void> add(MacDevice device, Outgoing message) async {
    await ready;
    state = [...state, message];
    _save();
    _watch(device);
    await _pump(device.nodeId);
  }

  Future<void> retry(String id) async {
    final o = state.where((o) => o.id == id).firstOrNull;
    if (o == null) return;
    o
      ..state = SendState.sending
      ..refusal = null;
    _changed();
    await _pump(o.to.node);
  }

  /// Takes a message back to be written again; null when the computer already has it.
  Outgoing? remove(String id, {bool keepFiles = false}) {
    final o = state.where((o) => o.id == id).firstOrNull;
    if (o == null) return null;
    state = [...state]..remove(o);
    _save();
    if (!keepFiles) o.files.forEach(forget);
    return o;
  }

  void _changed() {
    state = [...state];
    _save();
  }

  /// Follows the link of [device] while it has something to send.
  void _watch(MacDevice device) {
    _devices[device.nodeId] = device;
    _links[device.nodeId] ??= ref.listen(connectionNotifierProvider(device), (
      _,
      next,
    ) {
      if (next.value != null) {
        Future.microtask(() => _pump(device.nodeId));
      }
    });
  }

  /// Sends the waiting messages of one computer, one at a time, in the order they were written.
  Future<void> _pump(String node) async {
    final device = _devices[node];
    if (device == null || !_busy.add(node)) return;
    _timers.remove(node)?.cancel();
    final blocked = <String>{};
    try {
      while (ref.mounted) {
        final o = state
            .where(
              (o) =>
                  o.to.node == node &&
                  o.state != SendState.failed &&
                  !blocked.contains(_name(o.to)),
            )
            .firstOrNull;
        if (o == null) break;
        final mux = ref.read(connectionNotifierProvider(device)).value;
        if (mux == null || mux.isClosed) {
          _wait(node);
          break;
        }
        o.state = SendState.sending;
        _changed();
        // Held while a crew server is being updated: the daemon going down takes nothing new.
        if (o.to.kind == TargetKind.crew) {
          await ref.read(crewUpdatingProvider(device).notifier).whenBack();
          if (!ref.mounted || !state.contains(o)) continue;
        }
        final reply = await _send(mux, o);
        if (!ref.mounted) return;
        // Taken back while it was on its way.
        if (!state.contains(o)) continue;
        if (reply['ok'] == true) {
          state = [...state]..remove(o);
          _save();
          o.files.forEach(forget);
          _taken.add(o);
        } else if (reply['lost'] == true || mux.isClosed) {
          _wait(node);
          // A link that is up but did not answer: tried again shortly. A closed one comes back by itself.
          if (!mux.isClosed) {
            _timers[node] = Timer(resendAfter, () => _pump(node));
          }
          break;
        } else {
          o
            ..state = SendState.failed
            ..refusal = HostRefusal.fromReply(reply, computer: true);
          _changed();
          // What was written after it waits for the person: sent first it would be read out of order.
          blocked.add(_name(o.to));
        }
      }
    } finally {
      _busy.remove(node);
    }
  }

  void _wait(String node) {
    for (final o in state) {
      if (o.to.node == node && o.state == SendState.sending) {
        o.state = SendState.waiting;
      }
    }
    _changed();
  }

  Future<Map<String, dynamic>> _send(Multiplexer mux, Outgoing o) async {
    try {
      return switch (o.to.kind) {
        TargetKind.chat => await _chat(mux, o),
        TargetKind.terminal => await _terminal(mux, o),
        TargetKind.crew => await _crew(mux, o),
      };
    } on _Refused catch (e) {
      return e.reply;
    } on FileSystemException catch (e) {
      // A kept copy that is gone cannot be sent: said, never skipped.
      return {'ok': false, 'error': e.message};
    }
  }

  /// [a] sent in pieces; the reply of the last one.
  /// [part] of [a] is there, the ones before it whole.
  void _progress(Outgoing o, double part, Attachment a) {
    final total = o.files.fold(0, (sum, f) => sum + f.size);
    if (total == 0) return;
    final before = o.files
        .takeWhile((f) => f != a)
        .fold(0, (sum, f) => sum + f.size);
    o.progress = (before + part * a.size) / total;
    state = [...state];
  }

  Future<Map<String, dynamic>> _pieces(
    Outgoing o,
    Multiplexer mux,
    String cmd,
    Attachment a,
    Map<String, Object?> args,
  ) async {
    final upload = newClientId();
    final count = max(1, (a.size / chunkBytes).ceil());
    var reply = const <String, dynamic>{};
    for (var seq = 0; seq < count; seq++) {
      reply = await mux.call(cmd, {
        ...args,
        'upload': upload,
        'seq': seq,
        'data': base64.encode(a.read(seq * chunkBytes, chunkBytes)),
        'last': seq == count - 1,
      });
      if (reply['ok'] != true) throw _Refused(reply);
      _progress(o, (seq + 1) / count, a);
    }
    return (reply['data'] as Map).cast<String, dynamic>();
  }

  /// A terminal takes words only: each attachment is kept on the computer first and named by its path.
  Future<Map<String, dynamic>> _terminal(Multiplexer mux, Outgoing o) async {
    final paths = <String>[];
    for (final a in o.files) {
      if (a.remote == null) {
        final done = await _pieces(o, mux, 'pane_file_put', a, {
          'pane': o.to.id,
          'name': a.name,
        });
        a.remote = done['path'] as String;
        _save();
      }
      paths.add(a.remote!);
    }
    return mux.call('agent_send', {
      'pane': o.to.id,
      'text': withFiles(o.text, paths),
      if (o.steer) 'steer': true,
      'command_id': o.id,
    });
  }

  Future<Map<String, dynamic>> _chat(Multiplexer mux, Outgoing o) async {
    final conversation = o.to.id;
    final images = <Map<String, Object?>>[];
    final paths = <String>[];
    for (final a in o.files) {
      if (a.remote == null) {
        final done = await _pieces(
          o,
          mux,
          a.image ? 'chat_picture_put' : 'chat_file_put',
          a,
          {'conversation': conversation, if (!a.image) 'name': a.name},
        );
        a.remote = done[a.image ? 'hash' : 'path'] as String;
        _save();
      }
      a.image
          ? images.add({'mime': a.mime, 'hash': a.remote})
          : paths.add(a.remote!);
    }
    final text = withFiles(o.text, paths);
    final helper = o.helper;
    if (helper != null) {
      return mux.call('chat_tell', {
        'conversation': conversation,
        'client_id': o.id,
        'helper': helper,
        'text': text,
      });
    }
    return mux.call(o.steer ? 'chat_steer' : 'chat_send', {
      'conversation': conversation,
      'client_id': o.id,
      'text': text,
      if (images.isNotEmpty) 'images': images,
    });
  }

  Future<Map<String, dynamic>> _crew(Multiplexer mux, Outgoing o) async {
    final attachments = <Map<String, Object?>>[];
    for (final a in o.files) {
      if (a.size <= 256 * 1024) {
        attachments.add({
          'name': a.name,
          'mime': a.mime,
          'data_b64': base64.encode(a.bytes),
        });
        continue;
      }
      final upload = newClientId();
      final count = (a.size / chunkBytes).ceil();
      for (var seq = 0; seq < count; seq++) {
        final reply = await mux.call('crewmate_attachment_put', {
          'id': o.to.id,
          'upload': upload,
          'seq': seq,
          'data_b64': base64.encode(a.read(seq * chunkBytes, chunkBytes)),
          'last': seq == count - 1,
        });
        if (reply['ok'] != true) throw _Refused(reply);
        _progress(o, (seq + 1) / count, a);
      }
      attachments.add({'name': a.name, 'mime': a.mime, 'upload': upload});
    }
    return mux.call('crewmate_task', {
      'id': o.to.id,
      'prompt': o.text,
      'source': 'mobile',
      if (o.dictated) 'dictated': true,
      if (o.readOnly) 'read_only': true,
      if (attachments.isNotEmpty) 'attachments': attachments,
      'command_id': o.id,
    });
  }
}

class _Refused implements Exception {
  _Refused(this.reply);
  final Map<String, dynamic> reply;
}

/// The words with the files after them, as every client writes them (`apps/desktop/src/lib/chat/files.ts`,
/// `withFiles`/`cutFiles`).
String withFiles(String text, List<String> paths) => [
  if (text.trim().isNotEmpty) text.trimRight(),
  if (paths.isNotEmpty) paths.map(_fileMark).join('\n'),
].join('\n\n');

String _fileMark(String path) => path.contains(RegExp('[\\s"\']'))
    ? '@"${path.replaceAll('"', r'\"')}"'
    : '@$path';

final _marked = RegExp('^@(?:"((?:\\\\"|[^"])+)"|([^\\s"\']+))\$');
final _absolute = RegExp(r'^(?:/|[a-zA-Z]:[\\/]|\\\\)');

/// The words and the names of the files of a sent message, apart.
({String text, List<String> files}) cutFiles(String text) {
  final lines = text.split('\n');
  final files = <String>[];
  while (lines.isNotEmpty) {
    final m = _marked.firstMatch(lines.last.trim());
    final path = m?.group(1)?.replaceAll(r'\"', '"') ?? m?.group(2);
    if (path == null || !_absolute.hasMatch(path)) break;
    files.insert(0, path.split(RegExp(r'[\\/]')).last);
    lines.removeLast();
  }
  return files.isEmpty
      ? (text: text, files: files)
      : (text: lines.join('\n').trimRight(), files: files);
}
