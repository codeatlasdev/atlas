/// What a role can and cannot do, in words: ONE source on the phone for the invite sheet, the join sheet, the invite message
/// and the People screen. The phone's twin of the desktop's `crew/people/roleText.ts`: same ids, same English, same pt-BR
/// (`test/role_text_test.dart` holds both to hostd's `member_list` and to the desktop's catalog). Which role has which ability
/// is hostd's (`member_list.roles`); only the words are here, so a screen never says what hostd does not enforce.
library;

import 'package:atlas_mobile/core/ui/l10n.dart';

/// What the ability [id] lets a role do, worded to follow "can"; `null` for one this build does not know.
String? abilityPhrase(AppLocalizations l, String id) => switch (id) {
  'see' => l.mobile_crew_role_ability_see,
  'task' => l.mobile_crew_role_ability_task,
  'answer' => l.mobile_crew_role_ability_answer,
  'mode' => l.mobile_crew_role_ability_mode,
  'rails' => l.mobile_crew_role_ability_rails,
  'policy' => l.mobile_crew_role_ability_policy,
  'budgets' => l.mobile_crew_role_ability_budgets,
  'secrets' => l.mobile_crew_role_ability_secrets,
  'bypass' => l.mobile_crew_role_ability_bypass,
  'settings' => l.mobile_crew_role_ability_settings,
  'crew' => l.mobile_crew_role_ability_crew,
  'members' => l.mobile_crew_role_ability_members,
  'computer' => l.mobile_crew_role_ability_computer,
  _ => null,
};

/// The phrases of [ids], in order; an ability this build does not know is left out rather than shown raw.
List<String> abilityPhrases(AppLocalizations l, Iterable<String> ids) => [
  for (final id in ids) ?abilityPhrase(l, id),
];

/// The word for a role in a sentence ("operator"); [role] itself for one this build does not know. As a label use the
/// screen's own capitalised string.
String roleWord(AppLocalizations l, String role) => switch (role) {
  'owner' => l.mobile_crew_role_word_owner,
  'operator' => l.mobile_crew_role_word_operator,
  'viewer' => l.mobile_crew_role_word_viewer,
  _ => role,
};
