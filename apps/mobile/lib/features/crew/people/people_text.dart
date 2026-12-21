/// Words for the People screen that come from the role table of hostd (`member_list.roles`). The ability phrases are the join
/// sheet's; which role has which ability is hostd's, so the screen never claims what hostd does not enforce.
library;

import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart'
    show abilityPhrases;

/// A role as a label ("Operator"). Sentence case; in a sentence use [roleWord].
String roleLabel(AppLocalizations l, CrewRole role) => switch (role) {
  CrewRole.owner => l.mobile_crew_people_role_owner,
  CrewRole.operator => l.mobile_crew_people_role_operator,
  CrewRole.viewer => l.mobile_crew_people_role_viewer,
};

/// The abilities of [names], worded like the join sheet (one source: `role_text.dart`) and joined by commas.
String abilitySentence(AppLocalizations l, List<String> names) =>
    abilityPhrases(l, names).join(', ');
