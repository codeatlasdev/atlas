/// The words of the attention list, from what an entry is (`kind`, the card's kind) and what answering it takes.
library;

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/features/crew/chat/author_text.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

/// What is wrong or asked: "Wants to run Bash", "Needs a choice"...
String attentionTitle(AppLocalizations l, AttentionEntry e) => switch (e.kind) {
  AttentionKind.approval => l.mobile_crew_run_attention_approval(e.tool ?? ''),
  AttentionKind.question => l.mobile_crew_run_attention_question,
  AttentionKind.failed => l.mobile_crew_run_attention_failed,
  AttentionKind.budget => l.mobile_crew_run_attention_budget,
  AttentionKind.needs => l.mobile_crew_run_attention_needs,
  AttentionKind.mergeReady => l.mobile_crew_prs_title(e.ready),
  AttentionKind.card => switch (e.actionKind) {
    'connect_github' => l.mobile_crew_run_attention_card_connect_github,
    'provide_secret' => l.mobile_crew_run_attention_card_provide_secret,
    'input' => l.mobile_crew_run_attention_card_input,
    'choose' => l.mobile_crew_run_attention_card_choose,
    'sign_in_engine' => l.mobile_crew_run_attention_card_sign_in_engine,
    'add_trigger' => l.mobile_crew_run_attention_card_add_trigger,
    'refused' => l.mobile_crew_run_attention_card_refused,
    'dropped' => l.mobile_crew_run_attention_card_dropped,
    'prove_ui' => l.mobile_crew_run_attention_card_prove_ui,
    'uncertain_call' => l.mobile_crew_run_attention_card_uncertain_call,
    'delegation' => l.mobile_crew_run_attention_card_delegation,
    'unattended_engine' => l.mobile_crew_run_attention_card_unattended_engine,
    'engine_limit' => l.mobile_crew_run_attention_card_engine_limit,
    'approval' => l.mobile_crew_run_attention_card_approval,
    _ => l.mobile_crew_run_needs_you,
  },
  AttentionKind.unknown => l.mobile_crew_run_needs_you,
};

/// What answering means, from the command and the values it takes: "Allow or deny", "Raise the limit or stop the
/// task"...; null when nothing says.
String? answerMeaning(AppLocalizations l, AttentionEntry e) {
  final a = e.answer;
  // A question to an end user of an app: the team reads whom it waits for, there is nothing for them to answer (#1394).
  if (e.forEndUser != null) {
    return l.mobile_crew_people_waiting_for(
      authorName(l, e.forEndUser!, null),
    );
  }
  if (a.via == 'agent_approve') return l.mobile_crew_run_answer_allow_deny;
  if (a.via == 'crewmate_task') return l.mobile_crew_run_answer_new_task;
  if (a.via == 'crew_github_connect_resume') {
    return l.mobile_crew_run_answer_connect;
  }
  if (a.input == 'secret') return l.mobile_crew_run_answer_secret;
  if (a.values.contains('raise')) return l.mobile_crew_run_answer_raise_stop;
  if (a.values.contains('allow')) {
    return l.mobile_crew_run_answer_allow_deny_task;
  }
  if (a.values.contains('override')) {
    return l.mobile_crew_run_answer_retry_override;
  }
  if (a.values.contains('happened')) return l.mobile_crew_run_answer_happened;
  if (a.values.contains('dismiss')) return l.mobile_crew_run_answer_dismiss;
  if (a.values.contains('add')) return l.mobile_crew_run_answer_add_skip;
  if (a.values.contains('done')) return l.mobile_crew_run_answer_done;
  if (a.values.contains('retry')) return l.mobile_crew_run_retry;
  if (a.values.isNotEmpty) return l.mobile_crew_run_answer_pick;
  if (a.input == 'text') return l.mobile_crew_run_answer_text;
  return null;
}

/// Why a pull request was not merged, from hostd's code.
String prBlockedText(AppLocalizations l, String code, String detail) =>
    switch (code) {
      'moved' => l.mobile_crew_prs_blocked_moved,
      'checks_failed' => l.mobile_crew_prs_blocked_checks_failed(detail),
      'checks_pending' => l.mobile_crew_prs_blocked_checks_pending,
      'conflicts' => l.mobile_crew_prs_blocked_conflicts(detail),
      'review_required' => l.mobile_crew_prs_blocked_review_required,
      'draft' => l.mobile_crew_prs_blocked_draft,
      'gate_failed' => l.mobile_crew_prs_blocked_gate_failed,
      'behind' => l.mobile_crew_prs_blocked_behind(detail),
      'computing' => l.mobile_crew_prs_blocked_computing,
      'stacked' => l.mobile_crew_prs_blocked_stacked(detail),
      'retargeted' => l.mobile_crew_prs_blocked_retargeted(detail),
      'unreachable' => l.mobile_crew_prs_blocked_unreachable,
      'closed' => l.mobile_crew_prs_blocked_closed,
      _ => l.mobile_crew_prs_blocked_other(detail.isEmpty ? code : detail),
    };

/// How long an entry has waited: `42s`, `5m`, `2h 10m`.
String attentionAge(Duration d) {
  if (d.inSeconds < 60) return '${d.inSeconds}s';
  if (d.inMinutes < 60) return '${d.inMinutes}m';
  return '${d.inHours}h ${d.inMinutes % 60}m';
}

/// On a server with members (#1316): who asked for the work and, when the list shows everyone's, who it is for ("Asked by Luan ·
/// For Ana"). Null on a server that says neither.
String? attentionWho(
  AppLocalizations l,
  AttentionEntry e,
  CrewPeople? people,
  bool everyone,
) {
  final parts = [
    if (e.askedBy != null)
      l.mobile_crew_people_author_asked_by(authorNamed(l, e.askedBy!, people)),
    if (everyone && e.forMember != null && e.forMember != people?.me)
      l.mobile_crew_people_for(people?.nameOf(e.forMember!) ?? e.forMember!),
  ];
  return parts.isEmpty ? null : parts.join(' · ');
}
