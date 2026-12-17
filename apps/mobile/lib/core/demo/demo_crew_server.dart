/// The demo crew server: crewmates and their tasks, asks and action cards, the audit,
/// engine sign-ins and the pairing invite, in hostd's `crewmate_*` and `crew_*` shapes.
library;

import 'package:atlas_mobile/core/demo/demo_attachments.dart';
import 'package:atlas_mobile/core/demo/demo_bus.dart';
import 'package:atlas_mobile/core/demo/demo_crew.dart';

class DemoCrewServer {
  final DemoBus bus;

  DemoCrewServer(this.bus) {
    _crewmates.addAll(seedDemoCrew());
    // Add pending invite
    _pendingInvites.add({
      'url': 'atlas-mobile://pair?node=crew-server-1&code=CREWCODE&name=myserver&addr=192.168.1.10:4040',
      'name': 'myserver',
    });
  }

  final _crewmates = <String, DemoCrewmate>{};

  /// The crewmates of the demo crew server, by id.
  Map<String, DemoCrewmate> get crewmates => _crewmates;

  late final attachments = DemoAttachments(_crewmates);
  late final _ops = DemoCrewOps(_crewmates);
  var _paused = false;

  /// Engine sign-ins of the demo crew server: codex needs one, until the demo terminal "signs it in".
  final _engineState = <String, String>{
    'claude': 'signed_in',
    'codex': 'needs_signin',
    'omp': 'signed_in',
    'opencode': 'not_installed',
  };

  final _pendingInvites = <Map<String, String>>[];

  String? _createCrewmateTask(
    String? crewmateId,
    String prompt,
    String source,
    List<dynamic> images, {
    bool ui = false,
  }) {
    final crewmate = _crewmates[crewmateId];
    if (crewmate == null) return 'crewmate not found';
    final taskId = 'task-${bus.seq + 1}';
    final taken = attachments.takeImages(taskId, images);
    if (taken.error != null) return taken.error;
    bus.seq++;
    final ts = demoNowSeconds();
    final task = <String, dynamic>{
      'id': taskId,
      'ts': ts,
      'source': source,
      'prompt': prompt,
      'state': 'queued',
      'result': null,
      'error': null,
      'started_at': null,
      'finished_at': null,
      'steps': <Object?>[],
      if (taken.records.isNotEmpty) 'attachments': taken.records,
      if (ui) 'ui': true,
    };
    crewmate.tasks.insert(0, task);
    crewmate.queued++;
    // A paused crewmate holds its queue until it resumes.
    if (crewmate.status == 'active') _run(crewmate, task, ui: ui);
    return null;
  }

  /// Simulates a queued task running, then done. A task cancelled meanwhile (the crewmate was paused or archived)
  /// stays as it was.
  void _run(
    DemoCrewmate crewmate,
    Map<String, dynamic> task, {
    required bool ui,
  }) {
    bus.later(const Duration(milliseconds: 500), () {
      if (task['state'] != 'queued' || crewmate.status != 'active') return;
      task['state'] = 'running';
      task['started_at'] = demoNowSeconds();
      crewmate.state = 'working';
      crewmate.queued = (crewmate.queued - 1).clamp(0, 999);
      _pushCrewmateTask(crewmate, task);
    });
    bus.later(const Duration(milliseconds: 2800), () {
      if (task['state'] != 'running') return;
      if (ui) return _parkUnproven(crewmate, task);
      task['state'] = 'done';
      task['finished_at'] = demoNowSeconds();
      task['result'] =
          'This is a demo. On your real crew server, ${crewmate.agent} would run and return the result here.';
      crewmate.state = 'idle';
      crewmate.lastEntry = {
        'text': task['result'],
        'state': 'done',
        'ts': demoNowSeconds(),
      };
      _pushCrewmateTask(crewmate, task);
    });
  }

  /// `crewmate_pause` / `crewmate_archive` / `crewmate_resume` as hostd does them (idempotent): pausing or
  /// archiving cancels the running task (error `paused`) and holds the queue; resuming, from either, starts the
  /// held queue again. Every client is told by `crewmate_updated`.
  DemoReply _setStatus(String cmd, String? id) {
    final crewmate = _crewmates[id];
    if (crewmate == null) return DemoReply(error: 'crewmate $id not found');
    final to = switch (cmd) {
      'crewmate_pause' => 'paused',
      'crewmate_archive' => 'archived',
      _ => 'active',
    };
    if (crewmate.status != to) {
      crewmate.status = to;
      if (to != 'active') {
        for (final task in crewmate.tasks) {
          if (task['state'] != 'running') continue;
          task['state'] = 'cancelled';
          task['error'] = 'paused';
          task['finished_at'] = demoNowSeconds();
          crewmate.state = 'idle';
          _pushCrewmateTask(crewmate, task);
        }
      } else {
        for (final task in crewmate.tasks.reversed) {
          if (task['state'] == 'queued') {
            _run(crewmate, task, ui: task['ui'] == true);
          }
        }
      }
      bus.emit({'ev': 'crewmate_updated', 'crewmate_id': crewmate.id});
    }
    return DemoReply(data: {'id': crewmate.id, 'status': crewmate.status});
  }

  /// A UI task finishes with one capture of its own: not the two it needs, so it parks on `prove_ui` like
  /// hostd's gate does (`runner/gate.rs`), with the capture attached as the agent's image.
  void _parkUnproven(DemoCrewmate crewmate, Map<String, dynamic> task) {
    final id = task['id'] as String;
    final name = 'chromium-390-light.png';
    attachments.images['$id/$name'] = (mime: 'image/png', bytes: demoCapture);
    final records = [...?(task['attachments'] as List?)];
    records.add({
      'name': name,
      'mime': 'image/png',
      'bytes_len': demoCapture.length,
      'sha256': DemoAttachments.digest(demoCapture),
      'path': '.atlas/attachments/$id/$name',
      'source': 'agent',
    });
    task['attachments'] = records;
    task['state'] = 'waiting_action';
    task['result'] = 'Restyled the header.';
    task['action'] = {
      'kind': 'prove_ui',
      'reason': 'Could not prove it: this is a UI task and the agent attached 1 of 2 captures. It must look at the result (the capture tool: before and after, top and end of the page) before it is done.',
    };
    crewmate.state = 'idle';
    crewmate.waiting = task;
    _pushCrewmateTask(crewmate, task);
  }

  /// `crewmate_answer`: records the answer on the task whose open `ask` has that id, with hostd's own
  /// messages for what it refuses (neither key nor text; an ask that is not there or already answered).
  String? _answerAsk(Map<String, dynamic> args) {
    final key = args['key'] as String?;
    final text = args['text'] as String?;
    if (key == null && text == null) return 'key or text required';
    final id = args['id'] as String?;
    final askId = args['ask_id'] as String?;
    for (final task
        in _crewmates[id]?.tasks ?? const <Map<String, Object?>>[]) {
      final ask = task['ask'];
      if (ask is Map && ask['id'] == askId && ask['answered'] == null) {
        ask['answered'] = key != null
            ? {'kind': 'key', 'value': key}
            : {'kind': 'text', 'value': text};
        return null;
      }
    }
    return 'ask $askId not found for crewmate $id';
  }

  /// `crewmate_action_answer` for the cards the demo raises: `override` accepts the work, `retry` runs it
  /// again (with the owner's marked screenshot stored on the task); images go with a retry only, checked
  /// with the same rules as a task's. Anything else is refused, and the card keeps waiting.
  String? _answerAction(Map<String, dynamic> args) {
    final crewmate = _crewmates[args['id'] as String?];
    final task = crewmate?.tasks
        .where((t) => t['id'] == args['task'] && t['state'] == 'waiting_action')
        .firstOrNull;
    if (crewmate == null || task == null) {
      return 'no waiting-action task ${args['task']} for crewmate ${args['id']}';
    }
    final value = args['value'] as String? ?? '';
    final kind = (task['action'] as Map?)?['kind'];
    if (kind != 'prove_ui' && kind != 'refused') return null;
    if (value != 'override' && value != 'retry') {
      return 'this card is answered with "override" or "retry"';
    }
    final sent = (args['attachments'] as List?) ?? const [];
    if (sent.isNotEmpty && value != 'retry') {
      return 'images go with a retry, not with an override';
    }
    final existing = (task['attachments'] as List?) ?? const [];
    final taken = attachments.takeImages(
      task['id'] as String,
      sent,
      existing: existing,
    );
    if (taken.error != null) return taken.error;
    task['attachments'] = [...existing, ...taken.records];
    task['action'] = null;
    crewmate.waiting = null;
    if (value == 'override') {
      task['state'] = 'done';
      task['finished_at'] = demoNowSeconds();
      _pushCrewmateTask(crewmate, task);
    } else {
      // Run again: the demo agent takes its second capture and the work is proven.
      task['state'] = 'running';
      _pushCrewmateTask(crewmate, task);
      bus.later(const Duration(milliseconds: 1500), () {
        task['state'] = 'done';
        task['finished_at'] = demoNowSeconds();
        _pushCrewmateTask(crewmate, task);
      });
    }
    return null;
  }

  void _pushCrewmateTask(DemoCrewmate crewmate, Map<String, dynamic> task) {
    bus.emit({
      'ev': 'crewmate_task',
      'crewmate_id': crewmate.id,
      'task': {
        'id': task['id'],
        'state': task['state'],
        'result': task['result'],
        'error': task['error'],
      },
    });
  }

  /// `agent_approve` on a crewmate pane (`crew:<crewmateId>:<taskId>`). The decision goes to the audit as hostd's
  /// does (`source: person`, the phone as `device`, the person's comment), and an Allow for the task is kept so
  /// the same kind of call is not asked again.
  String? approve(
    String pane,
    String? req, {
    bool allow = true,
    String? scope,
    String? comment,
  }) {
    final parts = pane.split(':');
    if (parts.length < 2) return 'invalid crewmate pane';
    final crewmateId = parts[1];
    final crewmate = _crewmates[crewmateId];
    final pending = crewmate?.pendingApproval;
    if (crewmate == null || req == null || pending?['req'] != req) {
      return 'no such pending request';
    }
    final held = pending?['rail'] != null;
    _ops.record(crewmate.id, 'approval_decision', {
      'task_id': parts.length > 2 ? parts[2] : null,
      'req': req,
      'tool': pending?['tool_name'],
      'tool_input': pending?['tool_input'],
      'decision': allow ? 'allow' : 'deny',
      'source': 'person',
      'device': 'phone:demo0000phone',
      'wait_ms': 0,
      if (held) 'rail': pending?['rail'],
      if (allow && scope == 'task' && !held) 'scope': 'task',
      if (comment != null && comment.trim().isNotEmpty)
        'comment': comment.trim(),
    });
    crewmate.pendingApproval = null;
    crewmate.state = 'idle';
    bus.emit({'ev': 'agent_approval_done', 'req': req, 'pane_key': pane});
    return null;
  }

  DemoReply _refuse(String code, Map<String, Object?> args, String english) =>
      DemoReply(error: english, code: code, args: args);

  /// A mode change as hostd does it (`crew/approval.rs`): refused with its coded errors, a no-op when the
  /// mode is the same, otherwise audited, broadcast, and a call waiting that the new mode already allows is
  /// answered at once. `device` is who asked.
  DemoReply _setMode(
    DemoCrewmate? crewmate,
    String? id,
    String mode, {
    String device = 'phone:demo0000phone',
  }) {
    if (crewmate == null) return DemoReply(error: 'crewmate $id not found');
    if (!const ['ask', 'edits', 'bypass', 'full', 'auto'].contains(mode)) {
      return DemoReply(error: 'unknown mode "$mode"');
    }
    final to = mode == 'auto' ? 'bypass' : mode;
    if (!crewmate.approvalSupported && to != 'bypass') {
      return _refuse(
        'crew.approval.unsupported_engine',
        {'engine': crewmate.agent, 'mode': to},
        '${crewmate.agent} has no approval channel: it always runs unattended',
      );
    }
    if (to == 'bypass' && !_ops.allowBypass && crewmate.mode != 'bypass') {
      return _refuse(
        'crew.approval.bypass_disabled',
        const {},
        'bypass is not allowed on this crew',
      );
    }
    if (crewmate.mode != to) {
      _ops.record(crewmate.id, 'approval_mode_changed', {
        'from': crewmate.mode,
        'to': to,
        'device': device,
      });
      crewmate.mode = to;
      _redecidePending(crewmate);
      bus.emit({'ev': 'crewmate_updated', 'crewmate_id': crewmate.id});
    }
    return DemoReply(data: crewmate.toListEntry());
  }

  /// A call waiting when the mode changes is decided again at once: Bypass allows everything a rail does not
  /// hold, Accept edits the edit tools.
  void _redecidePending(DemoCrewmate crewmate) {
    final pending = crewmate.pendingApproval;
    if (pending == null || pending['rail'] != null) return;
    final tool = pending['tool_name'];
    final allowed =
        crewmate.mode == 'bypass' ||
        (crewmate.mode == 'edits' && (tool == 'Edit' || tool == 'Write'));
    if (!allowed) return;
    _ops.record(crewmate.id, 'approval_decision', {
      'req': pending['req'],
      'tool': tool,
      'tool_input': pending['tool_input'],
      'decision': 'allow',
      'source': 'mode',
      'wait_ms': 0,
    });
    crewmate.pendingApproval = null;
    crewmate.state = 'idle';
    bus.emit({
      'ev': 'agent_approval_done',
      'req': pending['req'],
      'pane_key': pending['pane_key'],
    });
  }

  /// `crew_settings_set`: the policy fields (both optional, like hostd's). Turning Bypass off takes every
  /// crewmate that can ask out of it (to Ask, audited as the owner's) and the default falls back to Ask.
  void _setCrewSettings(Map<String, dynamic> args) {
    _ops.shortReplies = args['short_replies'] as bool? ?? true;
    _ops.shortRepliesModel = args['short_replies_model'] as String?;
    final allow = args['allow_bypass'] as bool?;
    final fallback = args['default_approval'] as String?;
    if (allow != null) _ops.allowBypass = allow;
    if (fallback != null) _ops.defaultApproval = fallback;
    if (!_ops.allowBypass) {
      if (_ops.defaultApproval == 'bypass') _ops.defaultApproval = 'ask';
      for (final c in _crewmates.values) {
        if (c.approvalSupported && c.mode == 'bypass') {
          _setMode(c, c.id, 'ask', device: 'owner');
        }
      }
    }
  }

  /// The reply to `cmd`, or null when it is not one of this part's commands.
  DemoReply? handle(String cmd, Map<String, dynamic> args) {
    Object? data;
    String? error;
    switch (cmd) {
      case 'crewmate_list':
        data = {
          'host_name': 'demo-mac',
          'crewmates': [for (final b in _crewmates.values) b.toListEntry()],
          'paused': _paused,
        };
      case 'crew_pause' || 'crew_resume':
        _paused = cmd == 'crew_pause';
        _ops.record(null, _paused ? 'paused' : 'resumed', {});
        bus.emit({'ev': 'crew_paused', 'paused': _paused});
        data = <String, Object?>{};
      case 'crewmate_tasks':
        final crewmateId = args['id'] as String?;
        final crewmate = _crewmates[crewmateId];
        data = {'tasks': crewmate?.tasks ?? const []};
      case 'crewmate_pause' || 'crewmate_resume' || 'crewmate_archive':
        return _setStatus(cmd, args['id'] as String?);
      case 'crewmate_task':
        if (_crewmates[args['id'] as String?]?.status == 'archived') {
          return _refuse('crew.crewmate.archived', {
            'id': args['id'],
          }, 'crewmate ${args['id']} is archived');
        }
        error = _createCrewmateTask(
          args['id'] as String?,
          args['prompt'] as String? ?? '',
          args['source'] as String? ?? 'mobile',
          (args['attachments'] as List?) ?? const [],
          ui: args['ui'] as bool? ?? false,
        );
        data = error == null
            ? {
                'task': {'id': 'task-${bus.seq}', 'state': 'queued'},
              }
            : null;
      case 'crewmate_answer':
        error = _answerAsk(args);
        data = error == null ? <String, Object?>{} : null;
      case 'crewmate_action_answer':
        error = _answerAction(args);
        data = error == null ? <String, Object?>{} : null;
      case 'crewmate_attachment_put':
        error = attachments.putPiece(args);
        data = error == null ? <String, Object?>{'staged': 0} : null;
      case 'crewmate_attachment':
        final piece = attachments.attachmentPiece(args);
        error = piece.$2;
        data = piece.$1;
      case 'crewmate_memory':
        final crewmate = _crewmates[args['id'] as String?];
        final text = crewmate?.memory ?? '# Memory\nNothing saved yet.';
        data = {
          'text': text,
          'memory': {
            'bytes': text.length,
            'cap': 65536,
            'over': text.length > 65536,
            'archive_bytes': 0,
          },
        };
      case 'crewmate_memory_set':
        final crewmate = _crewmates[args['id'] as String?];
        crewmate?.memory = args['text'] as String? ?? '';
        data = <String, Object?>{};
      case 'crewmate_routine_set':
        final crewmate = _crewmates[args['id'] as String?];
        final routines = [
          for (final r in (args['routines'] as List?) ?? const [])
            (r as Map).cast<String, dynamic>(),
        ];
        // hostd validates the cron before saving; so does the demo, with the same message.
        final bad = routines.where(
          (r) => !demoCronOk(r['cron'] as String? ?? ''),
        );
        if (crewmate == null) {
          error = 'crewmate ${args['id']} not found';
        } else if (bad.isNotEmpty) {
          error = "invalid cron '${bad.first['cron']}'";
        } else {
          _ops.record(crewmate.id, 'config_changed', {
            'field': 'routines',
            'from': crewmate.routines,
            'to': routines,
          });
          crewmate.routines = routines;
        }
        data = error == null ? <String, Object?>{} : null;
      case 'crewmate_audit' || 'crew_audit':
        data = _ops.audit(
          cmd == 'crew_audit' ? null : args['id'] as String?,
          since: (args['since'] as num?)?.toInt(),
          limit: (args['limit'] as num?)?.toInt() ?? 100,
          kind: args['kind'] as String?,
        );
      case 'crewmate_usage':
        data = _ops.usage(
          args['id'] as String?,
          since: (args['since'] as num?)?.toInt() ?? 0,
        );
      case 'engine_limits':
        data = {
          'message': 'no machine-readable quota or rate-limit information is exposed by any supported engine CLI',
          'limits': <String, Object?>{},
        };
      case 'crew_settings_get':
        data = {
          'short_replies': _ops.shortReplies,
          'short_replies_model': _ops.shortRepliesModel,
          'default_approval': _ops.defaultApproval,
          'allow_bypass': _ops.allowBypass,
        };
      case 'crew_engine_status':
        data = {
          'engines': [
            for (final e in _engineState.entries)
              {'engine': e.key, 'state': e.value},
          ],
        };
      case 'crew_engine_login':
        final engine = args['engine'] as String? ?? '';
        if (!_engineState.containsKey(engine)) {
          error = 'unknown engine "$engine"';
        } else {
          // The demo terminal finishes the sign-in at once (the terminal itself is the fake one).
          _engineState[engine] = 'signed_in';
          data = {'engine': engine, 'pty': 'pty-signin-$engine'};
        }
      case 'crew_settings_set':
        _setCrewSettings(args);
        data = {
          'default_approval': _ops.defaultApproval,
          'allow_bypass': _ops.allowBypass,
        };
      case 'crewmate_set_approval':
        return _setMode(
          _crewmates[args['id'] as String?],
          args['id'] as String?,
          args['mode'] as String? ?? '',
        );
      case 'crewmate_create':
        final newId = 'crewmate-${_crewmates.length + 1}';
        // `mode` wins over `approval` (which also takes `auto`); neither: the crew's default.
        final asked = args['mode'] ?? args['approval'] ?? _ops.defaultApproval;
        final mode = asked == 'auto' ? 'bypass' : asked as String;
        if (mode == 'bypass' &&
            !_ops.allowBypass &&
            DemoCrewmate.supportsApproval(
              args['agent'] as String? ?? 'claude',
            )) {
          return _refuse(
            'crew.approval.bypass_disabled',
            const {},
            'bypass is not allowed on this crew',
          );
        }
        _crewmates[newId] = DemoCrewmate(
          newId,
          args['name'] as String? ?? 'Crewmate',
          args['agent'] as String? ?? 'claude',
          args['role'] as String? ?? '',
          mode: mode,
        );
        bus.emit({'ev': 'crewmate_updated', 'crewmate_id': newId});
        data = _crewmates[newId]!.toListEntry();
      case 'crewmate_update':
        // Only `approval` and `role` are edited on the demo; `approval` takes any of the four values.
        final crewmate = _crewmates[args['id'] as String?];
        final approval = args['approval'] as String?;
        if (approval != null) {
          final r = _setMode(crewmate, args['id'] as String?, approval);
          if (r.error != null) return r;
        }
        data = crewmate?.toListEntry() ?? <String, Object?>{};
      case 'crewmate_delete':
        _crewmates.remove(args['id'] as String?);
        data = <String, Object?>{};
      case 'crewmate_cancel':
        data = <String, Object?>{};
      case 'mobile_invites':
        data = {'invites': _pendingInvites};
      case 'mobile_invite_dismiss':
        final url = args['url'] as String?;
        _pendingInvites.removeWhere((i) => i['url'] == url);
        data = <String, Object?>{};
      case 'crew_github_status':
        data = {'installed': true, 'login': null};
      case 'crew_github_login_start':
        data = {
          'user_code': 'DEMO-1234',
          'verification_uri': 'https://github.com/login/device',
        };
      case 'crew_github_login_poll':
        data = {'state': 'pending'};
      case 'crew_github_logout':
        data = <String, Object?>{};
      default:
        return null;
    }
    return DemoReply(data: data, error: error);
  }
}
