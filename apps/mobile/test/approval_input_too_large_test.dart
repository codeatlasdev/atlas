// Q1 of the review of #1153: hostd leaves a tool input that is too large for an event out of it and sends a marker
// (`{truncated, bytes, sha256}`). The phone says so, in its language, with the size and the start of the digest, in the
// banner, the card and the audit line: it never prints the marker, and never reads it as a command.
import 'package:flutter/widgets.dart' show Locale;
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

final _marker = {'truncated': true, 'bytes': 5000000, 'sha256': 'ab' * 32};

void main() {
  final en = lookupAppLocalizations(const Locale('en'));
  final pt = lookupAppLocalizations(const Locale('pt'));

  test('a marker input is named by its size and the start of its digest', () {
    final text = approvalInputTooLarge(_marker, en)!;
    expect(text, contains('5000000'));
    expect(text, contains('ab' * 6));
    expect(text, isNot(contains('truncated')));
    expect(approvalInputTooLarge(_marker, pt)!, contains('grande demais'));
  });

  test('an input is not a marker unless it is one', () {
    expect(approvalInputTooLarge({'command': 'ls'}, en), isNull);
    expect(approvalInputTooLarge({'truncated': true, 'x': 1}, en), isNull);
    expect(approvalInputTooLarge(null, en), isNull);
  });

  test('the card shows the marker where it would show the command', () {
    CrewmatePendingApproval a(Object input) =>
        CrewmatePendingApproval.fromJson({
          'req': 'r1',
          'pane_key': 'crew:c1:t1',
          'tool_name': 'Write',
          'tool_input': input,
        });
    expect(approvalCommand(a({'command': 'make'}), en), 'make');
    expect(approvalCommand(a(_marker), en), contains('5000000'));
    expect(approvalCommand(a({'path': 'x'}), en), isNull);
  });

  test('an audit line of a marker input says so', () {
    final e = AuditEntry.fromJson({
      'kind': 'tool_call',
      'tool_name': 'Write',
      'tool_input': _marker,
    });
    expect(e.summaryIn(en), contains('5000000'));
    expect(e.summaryIn(en), isNot(contains('truncated')));
  });
}
