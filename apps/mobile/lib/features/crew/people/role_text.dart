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
  'merge' => l.mobile_crew_role_ability_merge,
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

/// What a role lacks, said in a few groups instead of one by one (the owner's nine abilities were six lines of text): a
/// group is said only when the role lacks every ability in it, the rest are said alone. The desktop's `cannotSentence`
/// (`crew/people/roleText.ts`) groups the same ids the same way. Only the wording is here: which abilities a role lacks
/// is hostd's.
List<String> cannotPhrases(AppLocalizations l, Iterable<String> ids) {
  final known = [
    for (final id in ids)
      if (abilityPhrase(l, id) != null) id,
  ];
  final groups = <(List<String>, String)>[
    (const ['task', 'answer', 'mode'], l.mobile_crew_role_group_work),
    (const ['rails', 'policy', 'bypass'], l.mobile_crew_role_group_guards),
    (const ['secrets', 'budgets'], l.mobile_crew_role_group_money),
    (
      const ['settings', 'crew', 'members', 'merge', 'computer'],
      l.mobile_crew_role_group_server,
    ),
  ];
  final said = <(int, String)>[];
  final grouped = <String>{};
  for (final (abilities, text) in groups) {
    if (!abilities.every(known.contains)) continue;
    grouped.addAll(abilities);
    said.add((
      abilities.map(known.indexOf).reduce((a, b) => a < b ? a : b),
      text,
    ));
  }
  for (var at = 0; at < known.length; at++) {
    if (!grouped.contains(known[at])) {
      said.add((at, abilityPhrase(l, known[at])!));
    }
  }
  said.sort((a, b) => a.$1.compareTo(b.$1));
  return [for (final (_, text) in said) text];
}

/// "a or b", "a, b, or c" ("a, b ou c" in Portuguese): the way the language lists what a person cannot do.
String orList(AppLocalizations l, List<String> items) => switch (items.length) {
  0 => '',
  1 => items.first,
  2 => l.mobile_crew_role_or_two(items[0], items[1]),
  _ => l.mobile_crew_role_or_last(
    items.sublist(0, items.length - 1).join(', '),
    items.last,
  ),
};
