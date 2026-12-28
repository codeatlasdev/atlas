// One wording of what a role can do, on the phone and the desktop, held to what hostd really sends. The role table is the
// reply of `member_list` (`testdata/crew/member_list_roles.json`, written by the hostd test
// `the_member_commands_refuse_what_cannot_be_and_survive_a_restart`); the desktop's words are its catalog
// (`i18n/messages/hostd_member`). A new ability in hostd with no phrase here, a phrase for one hostd dropped, or a sentence the two
// apps word differently fails this file.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/invite/invite_text.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart';

Map<String, dynamic> _json(String path) =>
    jsonDecode(File(path).readAsStringSync()) as Map<String, dynamic>;

void main() {
  final en = lookupAppLocalizations(const Locale('en'));
  final pt = lookupAppLocalizations(const Locale('pt'));
  final table = _json('../../testdata/crew/member_list_roles.json');
  final roles = [
    for (final r in table['roles'] as List)
      (
        role: (r as Map)['role'] as String,
        can: List<String>.from(r['can'] as List),
        cannot: List<String>.from(r['cannot'] as List),
      ),
  ];
  final ids = [
    for (final a in table['abilities'] as List) (a as Map)['id'] as String,
  ];

  test(
    'every ability and role hostd sends has a phrase, in both languages',
    () {
      expect(ids, isNotEmpty);
      for (final l in [en, pt]) {
        expect(
          abilityPhrases(l, ids),
          hasLength(ids.length),
          reason: '${l.localeName}: an ability hostd sends has no phrase',
        );
        for (final r in roles) {
          expect(
            roleWord(l, r.role),
            isNotEmpty,
            reason: '${l.localeName}: role ${r.role} has no word',
          );
          expect(
            abilityPhrases(l, [...r.can, ...r.cannot]),
            hasLength(ids.length),
            reason: 'a role says every ability once',
          );
        }
      }
      for (final r in roles) {
        expect(
          roleWord(pt, r.role),
          isNot(r.role),
          reason: 'pt: role ${r.role} is not translated',
        );
      }
      expect(abilityPhrase(en, 'teleport'), isNull);
      expect(roleWord(en, 'guest'), 'guest');
    },
  );

  test('the phone words no ability hostd does not have', () {
    final source = _json('../../i18n/messages/mobile_crew_role/en.json').keys;
    final worded = {
      for (final k in source)
        if (k.startsWith('mobile_crew_role_ability_'))
          k.substring('mobile_crew_role_ability_'.length),
    };
    expect(worded, ids.toSet());
  });

  test('the phone and the desktop word every ability and role the same, in English and in Portuguese', () {
    for (final (locale, file, l) in [
      ('en', 'en', en),
      ('pt-BR', 'pt-BR', pt),
    ]) {
      final desktop = _json('../../i18n/messages/hostd_member/$file.json');
      for (final id in ids) {
        expect(
          abilityPhrase(l, id),
          desktop['hostd_member_ability_$id'],
          reason: '$locale: ability $id',
        );
      }
      for (final r in roles) {
        expect(
          roleWord(l, r.role),
          desktop['hostd_member_role_${r.role}'],
          reason: '$locale: role ${r.role}',
        );
      }
    }
  });

  test('the phone groups what a role cannot do into the desktop\'s words, in English and in Portuguese', () {
    final operator = roles.firstWhere((r) => r.role == 'operator');
    final viewer = roles.firstWhere((r) => r.role == 'viewer');
    for (final (file, l) in [('en', en), ('pt-BR', pt)]) {
      final desktop = _json('../../i18n/messages/hostd_member/$file.json');
      String g(String id) => desktop['hostd_member_group_$id'] as String;
      expect(cannotPhrases(l, operator.cannot), [
        g('guards'),
        g('money'),
        g('server'),
      ], reason: file);
      expect(cannotPhrases(l, viewer.cannot), [
        g('work'),
        g('guards'),
        g('money'),
        g('server'),
      ], reason: file);
    }
    // A group is said only when the role lacks all of it.
    expect(cannotPhrases(en, ['budgets', 'settings']), [
      'change or raise a budget',
      "change the server's settings",
    ]);
    expect(cannotPhrases(en, ['teleport']), isEmpty);
  });

  test('the sentences of the real viewer and operator say what hostd enforces, in plain words', () {
    final viewer = roles.firstWhere((r) => r.role == 'viewer');
    expect(
      canSentence(en, viewer.can),
      'You can see crewmates, tasks and the audit.',
    );
    expect(
      cannotSentence(en, viewer.cannot),
      'You cannot take part in tasks and approvals, change what crewmates may do on their own, manage secrets and budgets, or manage the server, its crewmates and its members.',
    );
    final operator = roles.firstWhere((r) => r.role == 'operator');
    expect(canSentence(en, operator.can), contains('start and cancel tasks'));
    expect(
      cannotSentence(en, operator.cannot),
      isNot(contains('start and cancel tasks')),
    );
    expect(
      cannotSentence(pt, operator.cannot),
      'Você não pode mudar o que os crewmates podem fazer por conta própria, gerenciar segredos e orçamentos ou gerenciar o servidor, seus crewmates e seus membros.',
    );
    for (final said in [
      cannotSentence(en, viewer.cannot),
      cannotSentence(pt, viewer.cannot),
    ]) {
      expect(
        said,
        isNot(
          matches(RegExp(r'rail|bypass|co-authored', caseSensitive: false)),
        ),
      );
    }
    expect(
      cannotSentence(en, roles.firstWhere((r) => r.role == 'owner').cannot),
      isEmpty,
    );
  });
}
