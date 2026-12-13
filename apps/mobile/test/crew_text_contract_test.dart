import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_text.dart';

// The reply of a running task as hostd writes it (`crew_text`, `crew_text_since`, R12 #709): the fixtures are produced
// by Rust (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::stream_sync), never by hand; the desktop reads the
// same files.
List<dynamic> list(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as List<dynamic>;
Map<String, dynamic> obj(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

String spoken(TaskText s) => s.messages.map((m) => m.text).join();

void main() {
  final chunks = [
    for (final raw in list('crew_text_chunks.json')) TextChunk.tryParse(raw)!,
  ];

  test('the capability is the name a client asks for', () {
    expect(streamCap, 'crew_stream');
  });

  test('every line of the real fixture parses', () {
    expect(chunks, hasLength(4));
    expect(chunks[3].end, isTrue);
    expect(chunks[3].truncated, isTrue);
    expect(chunks[0].end, isFalse);
  });

  test(
    'the chunks in order spell the message, offsets counting characters',
    () {
      var s = const TaskText();
      for (final c in chunks) {
        final out = s.apply(c);
        expect(out.gap, isFalse);
        s = out.state;
      }
      expect(spoken(s), 'Looking at the failing tests, ol\u00e1 \u2713');
      expect(s.messages.single.chars, 35);
      expect(s.messages.single.ended, isTrue);
      expect(s.live, 'Looking at the failing tests, ol\u00e1 \u2713');
    },
  );

  test('a chunk already held changes nothing; an overlapping one adds only what is new', () {
    final first = const TaskText().apply(chunks[0]).state;
    expect(identical(first.apply(chunks[0]).state, first), isTrue);
    final two = first.apply(chunks[1]).state;
    expect(identical(two.apply(chunks[1]).state, two), isTrue);
    final early = TextChunk(
      crewmateId: '',
      taskId: chunks[1].taskId,
      messageId: chunks[1].messageId,
      offset: 11,
      text: 'the${chunks[1].text}',
    );
    expect(spoken(first.apply(early).state), 'Looking at the failing tests, ');
  });

  test('a chunk past what is held is a gap, and says where to read from', () {
    final first = const TaskText().apply(chunks[0]).state;
    final out = first.apply(chunks[2]);
    expect(out.gap, isTrue);
    expect(identical(out.state, first), isTrue);
    expect(first.heldOf(chunks[2].messageId), 14);
    expect(const TaskText().heldOf('x'), 0);
    // The first chunk of a message seen from the middle: a gap too.
    expect(const TaskText().apply(chunks[1]).gap, isTrue);
  });

  test(
    'the since reply is applied from its start; the pushes carry on from it',
    () {
      final since = obj('crew_text_since.json');
      final s = const TaskText().applySince(since)!;
      final text = (since['messages'] as List).first['text'] as String;
      expect(s.messages.single.id, 'message-1');
      expect(s.messages.single.text, text);
      expect(s.messages.single.ended, isFalse);
      final next = s.apply(
        TextChunk(
          crewmateId: '',
          taskId: '',
          messageId: 'message-1',
          offset: s.messages.single.chars,
          text: ' more',
          end: true,
        ),
      );
      expect(next.gap, isFalse);
      expect(next.state.messages.single.text, '$text more');
      // The same reply again changes nothing.
      expect(spoken(next.state.applySince(since)!), '$text more');
    },
  );

  test(
    'a settled task has no text of its own; what is not a chunk is not one',
    () {
      final s = const TaskText().apply(chunks[0]).state;
      expect(s.applySince({'messages': [], 'settled': true}), isNull);
      expect(TextChunk.tryParse({'ev': 'crew_text', 'task_id': 't'}), isNull);
      expect(TextChunk.tryParse(null), isNull);
    },
  );
}
