// The `merge_ready` entry as hostd serializes it (`crew::tests::prs`, `testdata/crew/`).
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_run.dart';

void main() {
  test('the entry reads as its pull requests, the failing one blocked', () {
    final entry = parseAttention(
      jsonDecode(
        File(
          '../../testdata/crew/crew_attention_merge_ready.json',
        ).readAsStringSync(),
      ),
    )!.single;
    expect(entry.kind, AttentionKind.mergeReady);
    expect(entry.ready, 2);
    expect(entry.prs.where((p) => p.mergeable).map((p) => p.head), ['a1', 'c1']);
    expect(entry.prs[1].blocker, 'checks_failed');
  });
}
