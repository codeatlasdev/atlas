// #1315: when two people answer the same approval or card, hostd refuses the second with `crew.card.answered {member, name, at}`
// and the phone words it itself ("Already answered by Luan · 14:02") instead of showing the English sentence of the server.
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

HostRefusal _answered(Map<String, dynamic> args) => HostRefusal.fromReply({
  'ok': false,
  'error': 'already answered by Luan at 14:02',
  'code': cardAnswered,
  'args': args,
});

void main() {
  final en = lookupAppLocalizations(const Locale('en'));
  final pt = lookupAppLocalizations(const Locale('pt', 'BR'));
  final at = DateTime(2026, 3, 2, 14, 2).millisecondsSinceEpoch ~/ 1000;
  final reply = _answered({'member': 'm-1a2b3c4d', 'name': 'Luan', 'at': at});

  test('a second answer to an approval or a card says who was first, in the phone language', () {
    expect(
      said(en, approvalFailure(en, reply)),
      'Already answered by Luan · 14:02',
    );
    expect(
      said(en, cardFailure(en, reply)),
      'Already answered by Luan · 14:02',
    );
    expect(said(pt, cardFailure(pt, reply)), 'Já respondido por Luan · 14:02');
  });

  test(
    'a refusal without the name or the time falls back to what the server said',
    () {
      final bare = _answered({'member': 'm-1a2b3c4d'});
      expect(
        said(en, cardFailure(en, bare)),
        'already answered by Luan at 14:02',
      );
      expect(said(en, cardFailure(en, StateError('offline'))), 'offline');
    },
  );
}

/// What a person reads: the sentence, or the sender's short reason under it.
String said(AppLocalizations l, Object error) {
  final p = Problem.brief(l, error);
  return p.reason ?? p.message;
}
