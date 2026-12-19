/// The words of an invite, written from the role table hostd sends (`can`, `cannot`): ability ids in, sentences out. The
/// ability and role wording is `people/role_text.dart`, shared with People.
library;

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart';

/// Where someone with no Atlas yet downloads it.
const installUrl = 'https://atlas.codeatlas.com.br/download/';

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
