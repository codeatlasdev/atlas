/// The demo computer with chosen commands answered by the test: late, never, refused or with other data.
library;

import 'dart:async';
import 'dart:convert';

import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';

/// What a scripted command answers: [data], or a refusal ([error] with hostd's [code]).
class Answer {
  const Answer(this.data) : error = null, code = null;
  const Answer.refused(String this.error, {this.code}) : data = null;
  final Object? data;
  final String? error;
  final String? code;
}

/// Answers one call; a future that never completes is a computer that never answers.
typedef Script = FutureOr<Answer> Function(Map<String, dynamic> args);

class ScriptedComputer implements Transport {
  ScriptedComputer(this.scripts, {List<String>? caps})
    : _inner = demoTransport() {
    if (caps != null) {
      scripts['info'] ??= (_) => Answer({'proto': kAppProto, 'caps': caps});
    }
    _inner.incomingLines.listen(_add);
  }

  final Map<String, Script> scripts;
  final Transport _inner;
  final _lines = StreamController<String>.broadcast();

  /// Every call the phone made, in order.
  final calls = <(String, Map<String, dynamic>)>[];

  Iterable<Map<String, dynamic>> sent(String cmd) =>
      calls.where((c) => c.$1 == cmd).map((c) => c.$2);

  /// A computer whose hostd stopped: the link is held and nothing comes over it.
  bool silent = false;

  void _add(String line) {
    if (!silent && !_lines.isClosed) _lines.add(line);
  }

  /// A push, as hostd sends it.
  void push(Map<String, Object?> event) => _add(jsonEncode(event));

  @override
  Stream<String> get incomingLines => _lines.stream;

  @override
  Future<void> sendLine(String line) async {
    final req = jsonDecode(line) as Map<String, dynamic>;
    final cmd = req['cmd'] as String;
    final args = (req['args'] as Map?)?.cast<String, dynamic>() ?? const {};
    calls.add((cmd, args));
    final script = scripts[cmd];
    if (script == null) return _inner.sendLine(line);
    Future.microtask(() => script(args)).then((a) {
      _add(
        jsonEncode(
          a.error == null
              ? {'id': req['id'], 'ok': true, 'data': a.data}
              : {
                  'id': req['id'],
                  'ok': false,
                  'error': a.error,
                  if (a.code != null) ...{
                    'code': a.code,
                    'args': <String, Object?>{},
                  },
                },
        ),
      );
    });
  }

  @override
  Future<void> close() async {
    await _inner.close();
    await _lines.close();
  }
}
