import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/invite/invite_text.dart';

void main() {
  final en = lookupAppLocalizations(const Locale('en'));
  final pt = lookupAppLocalizations(const Locale('pt'));

  test('the message names who invites, where, what the role allows (from the ids), the link and where to get Atlas', () {
    final text = inviteMessage(
      en,
      role: 'operator',
      server: 'Ship',
      link: 'https://atlas.codeatlas.com.br/join#invite=X',
      when: 'Dec 20, 2026 14:05',
      can: ['see', 'task'],
      cannot: ['secrets', 'teleport'],
      owner: 'Matheus',
    );
    expect(
      text,
      startsWith('Matheus invites you to Ship on Atlas as operator.'),
    );
    expect(
      text,
      contains(
        'You can see crewmates, tasks and the audit; start and cancel tasks.',
      ),
    );
    expect(
      text,
      contains('You cannot manage secrets.'),
      reason: 'an unknown ability is left out',
    );
    expect(text, contains('https://atlas.codeatlas.com.br/join#invite=X'));
    expect(text, contains(installUrl));
    expect(text, contains('expires Dec 20, 2026 14:05'));
  });

  test('an owner with no name is not called by a placeholder, and Portuguese has its own words', () {
    final first = inviteMessage(
      en,
      role: 'viewer',
      server: 'Ship',
      link: 'L',
      when: 'W',
      can: ['see'],
      cannot: [],
    );
    expect(first, startsWith("I'm inviting you to Ship on Atlas as viewer."));
    final br = inviteMessage(
      pt,
      role: 'operator',
      server: 'Ship',
      link: 'L',
      when: 'W',
      can: ['task'],
      cannot: [],
      owner: 'Ana',
    );
    expect(
      br,
      startsWith('Ana convida você para Ship no Atlas como operador.'),
    );
    expect(br, contains('Você pode iniciar e cancelar tarefas.'));
  });

  test('every ability hostd can send has a phrase in both languages', () {
    const ids = [
      'see',
      'task',
      'answer',
      'mode',
      'rails',
      'policy',
      'budgets',
      'secrets',
      'bypass',
      'settings',
      'crew',
      'members',
      'computer',
    ];
    for (final l in [en, pt]) {
      expect(abilityPhrases(l, ids), hasLength(ids.length));
    }
    expect(abilityPhrase(en, 'teleport'), isNull);
  });
}
