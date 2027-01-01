// Contract: the phone's permission-mode models read the REAL payloads of hostd (written by its serializer, never by
// hand): crew_permission_modes.json, crewmate_list.json and crew_settings*.json.
//   UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::permissions crew::tests::codex_home
// Incident this guards: the phone knew `approval: ask | auto`; hostd now decides every tool call by `mode`
// (ask, edits, bypass), keeps `approval` only as a reading aid, and codes its refusals.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart' show Locale;
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

final _l = lookupAppLocalizations(const Locale('en'));

Map<String, dynamic> _fixture(String name) =>
    jsonDecode(File('../../testdata/crew/$name').readAsStringSync())
        as Map<String, dynamic>;

Map<String, dynamic> _modes(String key) =>
    (_fixture('crew_permission_modes.json')[key] as Map).cast();

final _en = lookupAppLocalizations(const Locale('en'));
final _pt = lookupAppLocalizations(const Locale('pt'));

void main() {
  group('the mode of a crewmate — real crewmate payloads', () {
    test('Bypass, Accept edits and an engine with no channel', () {
      final bypass = CrewmateEntry.fromJson(_modes('crewmate_bypass'));
      expect(bypass.mode, PermissionMode.bypass);
      expect(bypass.approvalSupported, isTrue);

      final edits = CrewmateEntry.fromJson(_modes('crewmate_edits'));
      expect(edits.mode, PermissionMode.edits);
      expect(edits.approvalSupported, isTrue);

      final codex = CrewmateEntry.fromJson(_modes('crewmate_unsupported'));
      expect(
        codex.mode,
        PermissionMode.bypass,
        reason: 'an engine hostd does not stand behind always runs unattended',
      );
      expect(codex.approvalSupported, isFalse);
    });

    test(
      'the reply of crewmate_set_approval is the crewmate in its new mode',
      () {
        final now = CrewmateEntry.fromJson(_modes('set_approval'));
        expect(now.mode, PermissionMode.edits);
        expect(now.id, 'crewmate-fixture');
      },
    );

    test('the crew list carries a mode per crewmate', () {
      final list = parseCrewList(_fixture('crewmate_list.json'), 'x');
      final by = {for (final c in list.crewmates) c.id: c};
      expect(by['crewmate-working']!.mode, PermissionMode.ask);
      expect(by['crewmate-done']!.mode, PermissionMode.bypass);
      expect(by['crewmate-opencode']!.mode, PermissionMode.bypass);
      expect(by['crewmate-opencode']!.approvalSupported, isTrue);
    });

    test(
      'an engine with no sealed directory is told, and a sealed one is not',
      () {
        // Written by `crew::tests::codex_home` from a real list: an isolated codex whose home the helper could not make.
        final unsealed = CrewmateEntry.fromJson(
          (_fixture('crewmate_unsealed.json')).cast(),
        );
        expect(unsealed.engineUnsealed, isTrue);
        expect(unsealed.approvalSupported, isTrue);
        final sealed = CrewmateEntry.fromJson(_modes('crewmate_bypass'));
        expect(sealed.engineUnsealed, isFalse);
      },
    );

    test(
      'an older hostd without `mode` is read from `approval` (auto was Bypass)',
      () {
        expect(
          PermissionMode.ofEntry(const {'approval': 'auto'}),
          PermissionMode.bypass,
        );
        expect(
          PermissionMode.ofEntry(const {'approval': 'ask'}),
          PermissionMode.ask,
        );
        expect(PermissionMode.ofEntry(const {}), PermissionMode.ask);
      },
    );

    test(
      'a mode this build does not know falls back to what `approval` says',
      () {
        expect(
          PermissionMode.ofEntry(const {'mode': 'plan', 'approval': 'ask'}),
          PermissionMode.ask,
        );
      },
    );
  });

  group('a pending approval — real agent_approval payload', () {
    test(
      'keeps the rail that forced the question, and the task it belongs to',
      () {
        final pa = CrewmatePendingApproval.fromJson(_modes('pending_approval'));
        expect(pa.rail, ApprovalRail.protectedPath);
        expect(pa.taskId, 'task-fixture');
        expect(pa.toolName, 'Write');
        expect(pa.req, 'req-fixture');
      },
    );

    test(
      'one without a rail has none; an unknown rail is none, not a crash',
      () {
        expect(
          CrewmatePendingApproval.fromJson(const {
            'req': 'r',
            'pane_key': 'crew:a:b',
          }).rail,
          isNull,
        );
        expect(
          CrewmatePendingApproval.fromJson(const {
            'req': 'r',
            'rail': 'new_rail',
          }).rail,
          isNull,
        );
        expect(
          CrewmatePendingApproval.fromJson(const {
            'req': 'r',
            'rail': 'no_auto',
          }).rail,
          ApprovalRail.noAuto,
        );
      },
    );
  });

  group('crew settings — real crew_settings_get reply', () {
    test('default mode and Allow Bypass', () {
      final s = CrewSettings.fromJson(_fixture('crew_settings.json'));
      expect(s.defaultMode, PermissionMode.ask);
      expect(s.allowBypass, isTrue);
      final off = CrewSettings.fromJson(_modes('settings_no_bypass'));
      expect(off.allowBypass, isFalse);
      expect(off.defaultMode, PermissionMode.ask);
    });

    test('an older hostd without the fields: Ask, Bypass allowed', () {
      final s = CrewSettings.fromJson(const {'short_replies': true});
      expect(s.defaultMode, PermissionMode.ask);
      expect(s.allowBypass, isTrue);
    });

    test('a save sends both fields', () {
      final args = CrewSettings.fromJson(_modes('settings_no_bypass')).toArgs();
      expect(args['allow_bypass'], isFalse);
      expect(args['default_approval'], 'ask');
    });
  });

  // A hostd up to 1.5.0-alpha.33 has `full` beside `bypass`, and only its `full` never asks.
  group('an old crew server', () {
    CrewSettings old(bool allowFull) => CrewSettings.fromJson({
      'default_approval': 'ask',
      'allow_bypass': true,
      'allow_full_bypass': allowFull,
    });

    test('`full` is shown as Bypass', () {
      expect(
        PermissionMode.ofEntry(const {'mode': 'full', 'approval': 'auto'}),
        PermissionMode.bypass,
      );
    });

    test('Bypass is sent as `full` where it allows it, else as `bypass`', () {
      String sent(CrewSettings s) =>
          wireMode(PermissionMode.bypass, s.allowFullBypass);
      expect(sent(old(true)), 'full');
      expect(sent(old(false)), 'bypass');
      expect(sent(CrewSettings.fromJson(const {})), 'bypass');
      expect(wireMode(PermissionMode.edits, true), 'edits');
    });

    test(
      'its two switches are our one, and an unrelated save changes neither',
      () {
        final was = old(true);
        final same = was.toArgs(was: was);
        expect(same, isNot(contains('default_approval')));
        expect(same, isNot(contains('allow_full_bypass')));
        final off = was.copyWith(allowBypass: false).toArgs(was: was);
        expect(off['allow_bypass'], isFalse);
        expect(off['allow_full_bypass'], isFalse);
        final picked = was
            .copyWith(defaultMode: PermissionMode.bypass)
            .toArgs(was: was);
        expect(picked['default_approval'], 'full');
      },
    );
  });

  group('coded refusals — the real error reply', () {
    test('crew.approval.bypass_disabled keeps its code and is said in both languages', () {
      final reply = {
        'ok': false,
        'error': 'bypass is not allowed on this crew',
        ..._modes('refusal'),
      };
      final r = HostRefusal.fromReply(reply);
      expect(r.code, approvalBypassDisabled);
      expect(
        said(_en, modeFailure(_en, r)),
        _en.mobile_crew_mode_error_bypass_disabled,
      );
      expect(
        said(_pt, modeFailure(_pt, r)),
        _pt.mobile_crew_mode_error_bypass_disabled,
      );
      expect(
        said(_en, modeFailure(_en, r)),
        isNot(said(_pt, modeFailure(_pt, r))),
      );
    });

    test('unsupported_engine names the engine as the phone labels it', () {
      final r = HostRefusal.fromReply(const {
        'ok': false,
        'error': 'codex has no approval channel: it always runs unattended',
        'code': approvalUnsupportedEngine,
        'args': {'engine': 'codex', 'mode': 'ask'},
      });
      expect(said(_en, modeFailure(_en, r)), contains('Codex'));
      expect(said(_en, modeFailure(_en, r)), contains('Only Bypass applies'));
    });

    test('forbidden (a crewmate token) and a phone paired without the approve scope', () {
      final forbidden = HostRefusal.fromReply(const {
        'ok': false,
        'error': 'only the owner can change a permission mode',
        'code': approvalForbidden,
        'args': {},
      });
      expect(
        said(_en, modeFailure(_en, forbidden)),
        _en.mobile_crew_mode_error_forbidden,
      );
      final noScope = HostRefusal.fromReply(const {
        'ok': false,
        'error': 'forbidden: approve',
      });
      expect(noScope.missingApproveScope, isTrue);
      expect(
        said(_en, modeFailure(_en, noScope)),
        _en.mobile_crew_mode_error_no_access,
      );
      expect(
        said(_en, approvalFailure(_en, noScope)),
        _en.mobile_crew_mode_error_no_access,
      );
    });

    test('an uncoded refusal shows hostd\'s own text', () {
      final r = HostRefusal.fromReply(const {
        'ok': false,
        'error': 'crewmate x not found',
      });
      expect(r.code, isNull);
      expect(
        said(_en, modeFailure(_en, r)),
        _en.mobile_crew_mode_error_generic('crewmate x not found'),
      );
      expect(
        said(_en, approvalFailure(_en, r)),
        _en.mobile_crew_approval_failed('crewmate x not found'),
      );
    });
  });

  group('the answer to a prompt — agent_approve arguments', () {
    Map<String, Object?> args({
      bool allow = true,
      ApprovalScope scope = ApprovalScope.once,
      ApprovalRail? rail,
      String? comment,
    }) => approvalAnswerArgs(
      pane: 'crew:c:t',
      req: 'r1',
      allow: allow,
      scope: scope,
      rail: rail,
      comment: comment,
    );

    test('Allow once is the default: no scope, no comment', () {
      expect(args(), {'pane': 'crew:c:t', 'req': 'r1', 'allow': true});
    });

    test('Allow for this task sends scope task', () {
      expect(args(scope: ApprovalScope.task)['scope'], 'task');
    });

    test(
      'a call a rail held can only be allowed once: scope is never sent for it',
      () {
        expect(
          args(scope: ApprovalScope.task, rail: ApprovalRail.protectedPath),
          isNot(contains('scope')),
        );
      },
    );

    test('Deny never carries a scope, and keeps its comment', () {
      final a = args(
        allow: false,
        scope: ApprovalScope.task,
        comment: '  use the staging db  ',
      );
      expect(a, {
        'pane': 'crew:c:t',
        'req': 'r1',
        'allow': false,
        'comment': 'use the staging db',
      });
    });

    test(
      'a blank comment is not sent; one over 2000 characters is cut to 2000',
      () {
        expect(args(comment: '   '), isNot(contains('comment')));
        expect(
          (args(comment: 'x' * 2500)['comment']! as String).length,
          approvalCommentMax,
        );
      },
    );
  });

  group('the audit of a decision and of a switch — real entries', () {
    test('a decision names the tool, who answered and how', () {
      final e = AuditEntry.fromJson(_modes('audit_approval_decision'));
      expect(e.summaryIn(_l), 'Allowed Write (by the owner (desktop))');
      expect(e.summaryIn(_pt), 'Permitido: Write (pelo dono (desktop))');
    });

    test('a decision by the mode, by a grant, by a rail and by timeout', () {
      AuditEntry decision(Map<String, Object?> extra) => AuditEntry.fromJson({
        'seq': 1,
        'ts': 1,
        'kind': 'approval_decision',
        'tool': 'Bash',
        'decision': 'allow',
        ...extra,
      });
      expect(
        decision({'source': 'mode'}).summaryIn(_l),
        'Allowed Bash (by the mode)',
      );
      expect(
        decision({'source': 'grant'}).summaryIn(_l),
        'Allowed Bash (by a task grant)',
      );
      expect(
        decision({'source': 'rail', 'decision': 'deny'}).summaryIn(_l),
        'Denied Bash (held, nobody could answer)',
      );
      expect(
        decision({'source': 'timeout', 'decision': 'deny'}).summaryIn(_l),
        'Timed out Bash (nobody answered)',
      );
    });

    test('a mode change names both modes and who switched', () {
      final e = AuditEntry.fromJson(_modes('audit_approval_mode_changed'));
      expect(
        e.summaryIn(_l),
        'Mode changed from Edits without asking to Bypass (answered by desktop)',
      );
      expect(
        e.summaryIn(_pt),
        'Modo alterado de Edita sem perguntar para Bypass (respondido por desktop)',
      );
      expect(auditKindLabelIn(_en, e.kind), 'Mode changed');
      expect(auditKindLabelIn(_pt, e.kind), 'Modo alterado');
      expect(e.group, AuditGroup.approvals);
    });
  });
}

/// What a person reads: the sentence, or the sender's short reason under it.
String said(AppLocalizations l, Object error) {
  final p = Problem.brief(l, error);
  return p.reason ?? p.message;
}
