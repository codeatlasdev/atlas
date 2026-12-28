/// A crew server that answers what one task's run needs: its events, its reply so far and its pictures. And the run
/// as the chat mounts it: it reads the task's events once, then draws.
library;

import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';
import 'package:atlas_mobile/features/crew/run/run_activity.dart';

const onePixelPng =
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhWpQcQAAAABJRU5ErkJggg==';

class CrewActivityServer implements Transport {
  CrewActivityServer(this.lines, {this.files = const {}, this.task});
  final List<dynamic> lines;

  /// The one task of the crewmate `c1`, for a test that opens its chat.
  final Map<String, dynamic>? task;

  /// The bytes of a picture by name; any other name is a one-pixel picture.
  final Map<String, List<int>> files;

  /// The code every picture request is refused with.
  String? refuse;

  /// Names hostd cannot read any more, as it answers for a full file it dropped.
  final gone = <String>{};
  final asked = <String>[];
  final _in = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _in.stream;

  @override
  Future<void> close() async {
    if (!_in.isClosed) await _in.close();
  }

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final args = (m['args'] as Map?) ?? const {};
    Object data = <String, dynamic>{};
    String? code;
    switch (m['cmd']) {
      case 'info':
        data = {'proto': kAppProto};
      case 'crewmate_list' when task != null:
        data = {
          'crewmates': [
            {
              'id': 'c1',
              'name': 'Pat',
              'role': '',
              'agent': 'claude',
              'state': 'working',
            },
          ],
        };
      case 'crewmate_tasks' when task != null:
        data = {
          'tasks': [task],
        };
      case 'crew_run_since':
        data = {
          'events': [
            for (final l in lines)
              if ((l['seq'] as int) > (args['seq'] as int)) l,
          ],
          'more': false,
        };
      case 'crewmate_attachment':
        final name = args['name'] as String;
        asked.add(name);
        code = refuse;
        if (gone.contains(name)) code = 'gone';
        final bytes = files[name] ?? base64.decode(onePixelPng);
        data = {
          'mime': 'image/png',
          'data_b64': base64.encode(bytes),
          'last': true,
        };
    }
    scheduleMicrotask(
      () => _in.add(
        jsonEncode({
          'id': m['id'],
          'ok': code == null,
          if (code == null) 'data': data else 'error': 'forbidden: read',
          'code': ?code,
        }),
      ),
    );
  }
}

class ActivityHost extends ConsumerStatefulWidget {
  const ActivityHost({super.key, required this.task});
  final CrewmateTask task;

  @override
  ConsumerState<ActivityHost> createState() => _ActivityHostState();
}

class _ActivityHostState extends ConsumerState<ActivityHost> {
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => ref
          .read(crewRunProvider(demoDevice).notifier)
          .ensure('c1', widget.task.id),
    );
  }

  @override
  Widget build(BuildContext context) {
    ref.watch(crewRunProvider(demoDevice));
    return RunActivity(device: demoDevice, crewmateId: 'c1', task: widget.task);
  }
}
