import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/chat_wire.dart';

void main() {
  // The phone drew another agent's words in the person's bubble.
  test('words another agent wrote keep its name, the person\'s have none', () {
    final state = ChatThreadState();
    var seq = 0;
    void said(String turn, Map<String, Object?> prompt) => expect(
      state.apply({
        'ev': 'chat_run',
        'turn': turn,
        'seq': ++seq,
        'gen': 1,
        'ts': 1,
        'event': {'type': 'phase', 'phase': 'running'},
        'prompt': prompt,
      }),
      isTrue,
    );
    said('t1', {
      'client_id': 't1',
      'text': 'Which branch?',
      'from': {'kind': 'agent', 'name': 'web/codex'},
    });
    said('t2', {'client_id': 't2', 'text': 'Go on.'});
    expect(state.turns.map((t) => t.prompt?.from), ['web/codex', null]);
  });
}
