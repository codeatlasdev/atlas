/// The words that name a person in a chat shared by several people (#1316): "You", "Asked by Luan", "Eduardo (via Koatla)",
/// where a card was answered from, who is here and who is typing. Pure functions of the localizations.
library;

import 'package:atlas_mobile/core/protocol/crew_author.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/ui/l10n.dart' show AppLocalizations;

/// How [a] is named: "You" for the asker, the member as the People list has them now (a renamed member reads by their new
/// name, one who left by the name they had), "Eduardo (via Koatla)" for a person outside the crew.
String authorName(AppLocalizations l, CrewAuthor a, CrewPeople? people) {
  if (a.kind == AuthorKind.endUser) {
    return a.via == null
        ? a.name
        : l.mobile_crew_people_author_via(a.name, a.via!);
  }
  if (people != null && a.id == people.me) {
    return l.mobile_crew_people_author_you;
  }
  return people?.nameOf(a.id) ?? a.name;
}

/// The name without "You": a line that says who acted.
String authorNamed(AppLocalizations l, CrewAuthor a, CrewPeople? people) =>
    a.kind == AuthorKind.endUser
    ? authorName(l, a, people)
    : people?.nameOf(a.id) ?? a.name;

/// The line over a task's prompt: another person's reads "Asked by Luan", the asker's own "You".
String askedLine(AppLocalizations l, CrewAuthor a, CrewPeople? people) =>
    a.kind == AuthorKind.member && people != null && a.id == people.me
    ? l.mobile_crew_people_author_you
    : l.mobile_crew_people_author_asked_by(authorNamed(l, a, people));

String deviceName(AppLocalizations l, AnswerDevice d) => switch (d) {
  AnswerDevice.desktop => l.mobile_crew_people_from_desktop,
  AnswerDevice.phone => l.mobile_crew_people_from_phone,
  AnswerDevice.telegram => l.mobile_crew_people_from_telegram,
};
