/// The words of an invite, written from the role table hostd sends (`can`, `cannot`): ability ids in, phrases out. Never
/// a list of what a role may do: that is hostd's.
library;

import 'package:atlas_mobile/core/ui/l10n.dart';

/// Where someone with no Atlas yet downloads it.
const installUrl = 'https://atlas.codeatlas.com.br/download/';

/// What the ability [id] lets a role do, worded to follow "You can"; `null` for one this app does not know.
String? abilityPhrase(AppLocalizations l, String id) => switch (id) {
  'see' => l.mobile_crew_invite_ability_see,
  'task' => l.mobile_crew_invite_ability_task,
  'answer' => l.mobile_crew_invite_ability_answer,
  'mode' => l.mobile_crew_invite_ability_mode,
  'rails' => l.mobile_crew_invite_ability_rails,
  'policy' => l.mobile_crew_invite_ability_policy,
  'budgets' => l.mobile_crew_invite_ability_budgets,
  'secrets' => l.mobile_crew_invite_ability_secrets,
  'bypass' => l.mobile_crew_invite_ability_bypass,
  'settings' => l.mobile_crew_invite_ability_settings,
  'crew' => l.mobile_crew_invite_ability_crew,
  'members' => l.mobile_crew_invite_ability_members,
  'computer' => l.mobile_crew_invite_ability_computer,
  _ => null,
};

/// The phrases of [ids], in order; an ability this build does not know is left out.
List<String> abilityPhrases(AppLocalizations l, Iterable<String> ids) => [
  for (final id in ids) ?abilityPhrase(l, id),
];

/// The word for a role in a sentence ("operator").
String roleWord(AppLocalizations l, String role) => switch (role) {
  'operator' => l.mobile_crew_invite_role_operator.toLowerCase(),
  'viewer' => l.mobile_crew_invite_role_viewer.toLowerCase(),
  _ => role,
};

String canSentence(AppLocalizations l, Iterable<String> ids) {
  final p = abilityPhrases(l, ids);
  return p.isEmpty ? '' : l.mobile_crew_invite_can_sentence(p.join('; '));
}

String cannotSentence(AppLocalizations l, Iterable<String> ids) {
  final p = abilityPhrases(l, ids);
  return p.isEmpty ? '' : l.mobile_crew_invite_cannot_sentence(p.join('; '));
}

/// What the owner sends along with the link: who invites, to which server, what the role allows, the link, and where to
/// get Atlas. [when] is the expiry already formatted for the language.
String inviteMessage(
  AppLocalizations l, {
  required String role,
  required String server,
  required String link,
  required String when,
  required Iterable<String> can,
  required Iterable<String> cannot,
  String? owner,
}) {
  final word = roleWord(l, role);
  final c = canSentence(l, can);
  final n = cannotSentence(l, cannot);
  return owner == null || owner.isEmpty
      ? l.mobile_crew_invite_message_unnamed(
          server,
          word,
          c,
          n,
          link,
          installUrl,
          when,
        )
      : l.mobile_crew_invite_message_named(
          owner,
          server,
          word,
          c,
          n,
          link,
          installUrl,
          when,
        );
}
