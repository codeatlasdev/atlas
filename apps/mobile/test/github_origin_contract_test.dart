import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automations.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:flutter/widgets.dart' show Locale;

final _l = lookupAppLocalizations(const Locale('en'));

// Contract: a task from GitHub keeps its `origin`, and a GitHub automation round-trips every field
// hostd sends (authors, allow_auto, handle, assignee), from the file hostd's real serializer wrote.
// Incident guarded: the editors rebuilt the automation as {type, repo, events}, so saving an edit
// reset `authors` and `allow_auto` to their defaults on the server.
// Regenerate fixture: UPDATE_FIXTURES=1 cargo test -p atlas-host github_origin_fixture_is_real_payload

void main() {
  late Map<String, dynamic> fixture;

  setUpAll(() {
    fixture = jsonDecode(
      File('../../testdata/crew/github_origin.json').readAsStringSync(),
    ) as Map<String, dynamic>;
  });

  test('CrewmateTask parses the GitHub origin', () {
    final task = CrewmateTask.fromJson(
      (fixture['task'] as Map).cast<String, dynamic>(),
    );
    final o = task.origin;
    expect(o, isNotNull);
    expect(o!.repo, 'o/r');
    expect(o.kind, 'pr_review_comment');
    expect(o.number, 12);
    expect(o.commentId, 200);
    expect(o.branch, 'feat/parser');
    expect(o.replyCommentId, 9001);
  });

  // #803: a task from a PR event carries the PR's base.
  test('a ci_passed task keeps its kind, branch and base', () {
    final o = CrewmateTask.fromJson(
      (fixture['pr_task'] as Map).cast<String, dynamic>(),
    ).origin!;
    expect(o.kind, 'ci_passed');
    expect(o.number, 12);
    expect(o.branch, 'feat/parser');
    expect(o.base, 'main');
  });

  test('a task without an origin has none', () {
    final raw = Map<String, dynamic>.from(fixture['task'] as Map)
      ..remove('origin');
    expect(CrewmateTask.fromJson(raw).origin, isNull);
  });

  test('a GitHub trigger writes back every field it was read with', () {
    final kind = (fixture['trigger'] as Map)['kind'] as Map<String, dynamic>;
    final parsed = TriggerKind.fromJson(kind);
    expect(parsed, isA<GithubTrigger>());
    expect(parsed.toJson(), kind);
  });

  // #1061: the editor shows the rules hostd stored and sends them back as lists; an edit that removes them sends none.
  test(
    'the editor reads, edits and writes back the rules of a GitHub trigger',
    () {
      final kind = (fixture['trigger'] as Map)['kind'] as Map<String, dynamic>;
      final trigger = Trigger(
        id: 'gh',
        kind: TriggerKind.fromJson(kind),
        enabled: true,
        prompt: 'p',
      );
      final draft = AutomationDraft(trigger);
      expect(draft.githubRules.map((r) => (r.field, r.op, r.value.text)), [
        ('labels', 'any_of', 'area: crew'),
        ('head_branch', 'starts_with', 'fix/'),
      ]);
      expect(draft.buildKind().toJson(), kind);

      draft.githubRules.first.value.text = 'area: crew, bug';
      final sent = draft.buildKind().toJson()['filters'] as List;
      expect((sent.first as Map)['value'], ['area: crew', 'bug']);

      draft.githubRules.first.value.text = ' ';
      expect(draft.valid, isFalse);

      draft.githubRules.clear();
      final cleared = draft.buildKind().toJson();
      expect(cleared.containsKey('filters'), isFalse);
      expect(cleared['authors'], ['owner', 'member']);
    },
  );

  // #1322: a reply with no mention on an issue the crewmate worked on, and the window it keeps listening.
  test(
    'a comment task keeps its kind and comment, and the window round-trips',
    () {
      final o = CrewmateTask.fromJson(
        (fixture['comment_task'] as Map).cast<String, dynamic>(),
      ).origin!;
      expect(
        (o.kind, o.number, o.commentId, o.branch),
        ('issue_comment', 7, 101, null),
      );

      final kind = (fixture['trigger'] as Map)['kind'] as Map<String, dynamic>;
      final draft = AutomationDraft(
        Trigger(
          id: 'gh',
          kind: TriggerKind.fromJson(kind),
          enabled: true,
          prompt: 'p',
        ),
      );
      expect(draft.githubFollowDays.text, '14');
      expect(draft.buildKind().toJson()['follow_days'], 14);

      draft.githubFollowDays.text = '30';
      expect(draft.buildKind().toJson()['follow_days'], 30);
      draft.githubFollowDays.text = '';
      expect(draft.buildKind().toJson().containsKey('follow_days'), isFalse);
      expect(draft.valid, isTrue);
      for (final bad in ['366', '9999999999999999999']) {
        draft.githubFollowDays.text = bad;
        expect(draft.valid, isFalse, reason: bad);
      }
    },
  );

  test('the new events read as sentences, not as raw keys', () {
    String d(List<String> e) =>
        describeTrigger(_l, GithubTrigger(repo: 'o/r', events: e));
    expect(d(['mention']), 'When you receive a mention in o/r');
    expect(d(['issue_assigned']), 'When an issue is assigned to you in o/r');
    expect(d(['pr_review_comment']), 'When a PR gets a review comment in o/r');
    expect(d(['ci_passed']), 'When CI passes in o/r');
    expect(d(['pr_synchronize']), 'When commits are pushed to a PR in o/r');
    expect(
      d(['issue_comment']),
      'When someone comments on an issue or PR in o/r',
    );
    expect(d(['workflow_run']), 'When a workflow finishes in o/r');
    expect(
      d(['deployment_status', 'workflow_run']),
      'When a deploy finishes or a workflow finishes in o/r',
    );
  });
}
