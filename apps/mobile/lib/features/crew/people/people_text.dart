/// Words for the People screen that come from the role table of hostd (`member_list.roles`): the abilities a role has, worded
/// the same way as the desktop's People section and the join sheet. Only the words live here; which role has which ability is
/// hostd's, so the screen never claims what hostd does not enforce.
library;

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// A role as a label ("Operator"). Sentence case; in a sentence use [roleWord].
String roleLabel(AppLocalizations l, CrewRole role) => switch (role) {
  CrewRole.owner => l.mobile_crew_people_role_owner,
  CrewRole.operator => l.mobile_crew_people_role_operator,
  CrewRole.viewer => l.mobile_crew_people_role_viewer,
};

/// What an ability of `member_list.abilities` lets a role do ("answer cards and approvals"); null for one this build does
/// not know, which is left out rather than shown raw.
String? abilityWords(AppLocalizations l, String ability) => switch (ability) {
  'see' => l.mobile_crew_people_ability_see,
  'task' => l.mobile_crew_people_ability_task,
  'answer' => l.mobile_crew_people_ability_answer,
  'mode' => l.mobile_crew_people_ability_mode,
  'rails' => l.mobile_crew_people_ability_rails,
  'policy' => l.mobile_crew_people_ability_policy,
  'budgets' => l.mobile_crew_people_ability_budgets,
  'secrets' => l.mobile_crew_people_ability_secrets,
  'bypass' => l.mobile_crew_people_ability_bypass,
  'settings' => l.mobile_crew_people_ability_settings,
  'crew' => l.mobile_crew_people_ability_crew,
  'members' => l.mobile_crew_people_ability_members,
  'computer' => l.mobile_crew_people_ability_computer,
  _ => null,
};

/// The abilities of [names], worded and joined by the locale's list punctuation.
String abilitySentence(AppLocalizations l, List<String> names) =>
    [for (final a in names) ?abilityWords(l, a)].join(', ');
