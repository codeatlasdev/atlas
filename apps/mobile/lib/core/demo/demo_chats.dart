/// The chats of the demo computer, in hostd's `chat_*` shapes: one that asks a question, with a helper of another
/// engine that already finished. What is sent gets a short answer.
library;

import 'package:atlas_mobile/core/demo/demo_bus.dart';

class _Chat {
  _Chat(this.id, this.agent, this.title);
  final String id;
  final String agent;
  final String title;
  String? name;
  String? instructions;
  String? parent;
  Map<String, Object?>? ask;
  final events = <Map<String, Object?>>[];
  int updated = demoNow();

  /// Client ids already taken: the same one is never sent twice.
  final taken = <String>{};
}

class DemoChats {
  DemoChats(this.bus) {
    final coupon = _chat('demo-chat-coupon', 'claude', 'Welcome discount');
    final helper = _chat('demo-chat-helper', 'omp', 'Check the price list')
      ..parent = coupon.id;
    _say(coupon, 't1', prompt: 'Make the welcome discount work at checkout');
    _event(coupon, 't1', {
      'type': 'message',
      'id': 'm1',
      'text': 'The coupon is checked only when it is created. I asked a helper to read the price list.',
      'last': false,
    });
    _event(
      coupon,
      't1',
      {
        'type': 'child',
        'id': helper.id,
        'kind': 'delegation',
        'agent': 'omp',
        'name': 'price-reader',
        'title': 'Check the price list',
        'brief': 'Read the price list and say which items the discount covers',
        'state': 'done',
      },
      extra: {'chat': helper.id},
    );
    coupon.ask = {
      'id': 'demo-question',
      'kind': 'question',
      'tool': 'AskUserQuestion',
      'questions': [
        {
          'id': 'scope',
          'question': 'Should the discount apply to gift cards too?',
          'options': [
            {'label': 'No', 'description': 'Only to products'},
            {'label': 'Yes'},
          ],
        },
      ],
    };
    _event(
      coupon,
      't1',
      {
        'type': 'approval_held',
        'req': 'demo-question',
        'tool': 'AskUserQuestion',
      },
      extra: {'ask': coupon.ask},
    );
    _event(coupon, 't1', {
      'type': 'phase',
      'phase': 'waiting',
      'on': 'question',
    });

    _say(helper, 'h1', prompt: 'Read the price list');
    _event(helper, 'h1', {
      'type': 'message',
      'id': 'h-m1',
      'text': 'The discount covers 12 products. Gift cards are listed apart.',
      'last': true,
    });
    _event(helper, 'h1', {'type': 'phase', 'phase': 'done'});
    _seeding = false;
  }

  /// What is there when the demo opens began a while ago.
  bool _seeding = true;

  final DemoBus bus;
  final _chats = <String, _Chat>{};

  _Chat _chat(String id, String agent, String title) =>
      _chats[id] = _Chat(id, agent, title);

  void _event(
    _Chat chat,
    String turn,
    Map<String, Object?> event, {
    Map<String, Object?> extra = const {},
  }) {
    final line = <String, Object?>{
      'ev': 'chat_run',
      'conversation': chat.id,
      'turn': turn,
      'seq': chat.events.length + 1,
      'gen': 1,
      'ts': demoNow() ~/ 1000 - (_seeding ? 150 : 0),
      'event': event,
      ...extra,
    };
    chat.events.add(line);
    chat.updated = demoNow();
    bus.emit(line);
  }

  void _say(_Chat chat, String turn, {required String prompt}) => _event(
    chat,
    turn,
    {'type': 'phase', 'phase': 'running'},
    extra: {
      'prompt': {'client_id': turn, 'text': prompt, 'steer': false},
    },
  );

  Map<String, Object?> _view(_Chat c) => {
    'conversation': c.id,
    'agent': c.agent,
    'cwd': '/Users/demo/orbit-shop',
    'title': c.title,
    'running': false,
    'released': false,
    'capabilities': {'steer': true, 'images': true, 'models': true},
    'options': {
      'models': [
        {'id': 'default', 'label': 'Default', 'efforts': <String>[]},
        {'id': 'fast', 'label': 'Fast', 'efforts': <String>[]},
      ],
      'model': 'default',
    },
    'queue': {'items': <Object>[], 'paused': false, 'steering': <Object>[]},
    'asks': [?c.ask],
    'profile': {
      if (c.name != null) 'name': c.name,
      if (c.instructions != null) 'instructions': c.instructions,
    },
  };

  List<Map<String, Object?>> _rows() => [
    for (final c in _chats.values)
      {
        'id': 'chat:${c.id}',
        'kind': 'chat',
        'conversation': c.id,
        'agent': c.agent,
        'name': c.name ?? 'orbit-shop/${c.agent}',
        'title': c.title,
        'project': 'orbit-shop',
        'state': c.ask != null ? 'waiting' : 'done',
        'needs': c.ask != null ? 'question' : null,
        'since_ms': c.updated,
        'queued': 0,
        if (c.parent != null) 'parent': 'chat:${c.parent}',
        if (c.name != null) 'profile': {'name': c.name},
        'subs': {'running': 0, 'waiting': 0, 'done': 0, 'failed': 0},
      },
  ];

  /// A chat command's reply, or null for a command that is not one.
  DemoReply? handle(String cmd, Map<String, dynamic> args) {
    if (cmd == 'agents_overview') {
      return DemoReply(data: {'rev': '${bus.seq++}', 'agents': _rows()});
    }
    if (cmd == 'push_wants') return const DemoReply(data: <String, Object?>{});
    if (!cmd.startsWith('chat_')) return null;
    // The demo computer keeps no session files of its own.
    if (cmd == 'chat_sessions') {
      return const DemoReply(data: {'sessions': <Object>[]});
    }
    if (cmd == 'chat_list') {
      return DemoReply(
        data: {
          'chats': [for (final c in _chats.values) _view(c)],
        },
      );
    }
    var chat = _chats[args['conversation']];
    if (cmd == 'chat_open' && args['conversation'] == null) {
      final id = 'demo-chat-${bus.seq++}';
      chat = _chat(id, args['agent'] as String? ?? 'omp', '');
    }
    if (chat == null) {
      return const DemoReply(
        error: 'there is no such chat',
        code: 'chat.unknown_conversation',
      );
    }
    final c = chat;
    switch (cmd) {
      case 'chat_open':
        return DemoReply(data: _view(c));
      case 'chat_since':
        final seq = (args['seq'] as num?)?.toInt() ?? 0;
        return DemoReply(
          data: {
            'gen': 1,
            'seq': c.events.length,
            'events': [
              for (final e in c.events)
                if ((e['seq'] as int) > seq) e,
            ],
            'more': false,
            'truncated': false,
          },
        );
      case 'chat_send' || 'chat_steer':
        final id = args['client_id'] as String;
        if (c.taken.add(id)) {
          _say(c, id, prompt: args['text'] as String? ?? '');
          bus.later(const Duration(milliseconds: 1500), () {
            _event(c, id, {
              'type': 'message',
              'id': 'a-$id',
              'text': 'This is a demo, so nothing ran. On your own computer the agent would answer here, live.',
              'last': true,
            });
            _event(c, id, {'type': 'phase', 'phase': 'done'});
          });
        }
      case 'chat_answer':
        c.ask = null;
        _event(c, 't1', {
          'type': 'approval_resolved',
          'req': args['ask'],
          'decision': 'allow',
          'source': 'phone',
        });
        _event(c, 't1', {'type': 'phase', 'phase': 'done'});
      case 'chat_profile':
        c.name = (args['name'] as String?)?.isEmpty ?? true
            ? null
            : args['name'] as String;
        c.instructions = args['instructions'] as String?;
      case 'chat_picture_put':
        return DemoReply(
          data: args['last'] == true ? {'hash': '${args['upload']}'} : null,
        );
      case 'chat_file_put':
        return DemoReply(
          data: args['last'] == true
              ? {'path': '/Users/demo/.atlas/files/${args['name']}'}
              : null,
        );
      case 'chat_commands':
        return const DemoReply(
          data: {
            'commands': [
              {'name': 'compact', 'description': 'Compact the context'},
            ],
          },
        );
    }
    return const DemoReply(data: <String, Object?>{});
  }
}
