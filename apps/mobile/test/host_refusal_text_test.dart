// What a person reads when hostd refuses the Crew tab's read (#1391): the refusal's stable `code` and `args` (hostd's
// `REPLY_CODES`, the real wire shapes in the desktop's `hostd-reply-errors.json`) said in the phone's language, naming what is
// missing and who can grant it. Never hostd's code or its English text: "forbidden".
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/host_refusal_text.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';
import 'package:atlas_mobile/features/crew/people/role_text.dart';

import 'support/demo_harness.dart';

/// The reply hostd really sends for [code] (`testdata/hostd/hostd-reply-errors.json`, written by hostd's own
/// test): the first with these [args] when given.
Map<String, dynamic> _wire(String code, [Map<String, dynamic>? args]) {
  final all =
      (jsonDecode(
            File('../../testdata/hostd/hostd-reply-errors.json')
                .readAsStringSync(),
          ) as Map<String, dynamic>)['errors']
          as List;
  final hit = all.cast<Map<String, dynamic>>().firstWhere(
    (e) =>
        e['code'] == code &&
        (args == null ||
            args.entries.every((a) => (e['args'] as Map)[a.key] == a.value)),
  );
  return {
    'ok': false,
    'error': hit['message'],
    'code': code,
    'args': hit['args'],
  };
}

HostRefusal _refusal(Map<String, dynamic> reply) =>
    HostRefusal.fromReply(reply);

final _en = lookupAppLocalizations(const Locale('en'));
final _pt = lookupAppLocalizations(const Locale('pt'));

void main() {
  group('the sentence of each refusal', () {
    test('a device without the scope says which one, and who can grant it', () {
      final r = _refusal(_wire('device.forbidden', {'scope': 'term_write'}));
      expect(
        hostRefusalText(_en, r, where: 'Studio'),
        "This phone's access to Studio does not include typing in terminals. "
        'Ask the owner of the crew server to allow it: Atlas Desktop → Settings → Mobile.',
      );
      expect(
        hostRefusalText(_pt, r, where: 'Studio'),
        contains('digitar em terminais'),
      );
    });

    test('every scope has words of its own, in both languages', () {
      for (final scope in [
        'read',
        'act',
        'approve',
        'term_read',
        'term_write',
      ]) {
        final r = _refusal({
          'ok': false,
          'error': 'forbidden: $scope',
          'code': 'device.forbidden',
          'args': {'scope': scope},
        });
        for (final l in [_en, _pt]) {
          final text = hostRefusalText(l, r, where: 'Studio');
          expect(
            text,
            isNot(contains(scope)),
            reason: '$scope in ${l.localeName}',
          );
          expect(text, contains('Studio'));
        }
      }
    });

    test(
      'a role that may not names the role, the ability and the role needed',
      () {
        final r = _refusal(_wire('crew.member.forbidden', {'ability': 'task'}));
        expect(
          hostRefusalText(_en, r, where: 'Studio'),
          'Your role on this crew is viewer. To start and cancel tasks you need the operator role. '
          'Ask the owner of the crew server.',
        );
        expect(
          hostRefusalText(_pt, r, where: 'Studio'),
          'Seu papel neste crew é visualizador. Para iniciar e cancelar tarefas você precisa do papel operador. '
          'Peça ao dono do crew server.',
        );
      },
    );

    test(
      'somebody of some projects is told that, never that they need a role',
      () {
        final r = _refusal(
          _wire('crew.member.forbidden', {'reach': 'projects'}),
        );
        expect(
          hostRefusalText(_en, r, where: 'Studio'),
          'This is not open to you: you are on this server for some of its projects only. Ask its owner.',
        );
        expect(
          hostRefusalText(_pt, r, where: 'Studio'),
          isNot(contains('papel')),
        );
      },
    );

    test(
      'a device whose member is gone says the owner has to assign it again',
      () {
        final r = _refusal(_wire('crew.member.unknown'));
        expect(hostRefusalText(_en, r, where: 'Studio'), contains('assign'));
        expect(hostRefusalText(_pt, r, where: 'Studio'), contains('atribu'));
      },
    );

    test(
      'a code this app does not know gets the generic sentence, never the code',
      () {
        final r = _refusal({
          'ok': false,
          'error': 'the moon is in the wrong phase',
          'code': 'crew.moon.phase',
          'args': {},
        });
        for (final l in [_en, _pt]) {
          final text = hostRefusalText(l, r, where: 'Studio');
          expect(text, contains('Studio'));
          expect(text, isNot(contains('crew.moon.phase')));
          expect(text, isNot(contains('moon')));
        }
      },
    );

    test('an old hostd without codes: "forbidden" is the missing permission, not a word to show', () {
      for (final raw in ['forbidden', 'forbidden: read']) {
        final r = _refusal({'ok': false, 'error': raw});
        final text = hostRefusalText(_pt, r, where: 'Studio');
        expect(text, isNot(contains('forbidden')));
        expect(text, contains('Studio'));
      }
      // The scope an old hostd names is still said.
      expect(
        hostRefusalText(
          _en,
          _refusal({'ok': false, 'error': 'forbidden: read'}),
          where: 'Studio',
        ),
        contains('viewing the crew'),
      );
    });

    test('a failure with a text and no code keeps its own words', () {
      final r = _refusal({'ok': false, 'error': 'queue is full'});
      expect(hostRefusalText(_en, r, where: 'Studio'), 'queue is full');
    });
  });

  group('the Crew tab with a computer that refuses the read', () {
    const mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
    const studio = MacDevice(nodeId: 'mac-2', name: 'Studio');

    Future<void> pump(WidgetTester t, Locale locale, double scale) async {
      // Tall: a list builds only what is near the screen, and these cards are long in Portuguese at the largest text.
      await t.binding.setSurfaceSize(const Size(393, 10000));
      addTearDown(() => t.binding.setSurfaceSize(null));
      t.platformDispatcher.textScaleFactorTestValue = scale;
      addTearDown(t.platformDispatcher.clearAllTestValues);
      // Two computers that both refuse (the card of each says why): a viewer's role on one, a missing scope on the other.
      final replies = {
        mac.nodeId: _wire('crew.member.forbidden', {'ability': 'task'}),
        studio.nodeId: _wire('device.forbidden', {'scope': 'term_write'}),
      };
      await t.pumpWidget(
        ProviderScope(
          overrides: [
            macStorageProvider.overrideWithValue(DemoStorage([mac, studio])),
            transportFactoryProvider.overrideWithValue(
              (d, _) async => _Refuses(replies[d.nodeId]!),
            ),
          ],
          child: MaterialApp(
            theme: atlasTheme(),
            locale: locale,
            localizationsDelegates: atlasLocalizationsDelegates,
            supportedLocales: AppLocalizations.supportedLocales,
            home: const CrewScreen(),
          ),
        ),
      );
      for (var i = 0; i < 20; i++) {
        await t.pump(const Duration(milliseconds: 50));
      }
    }

    // A member's phone is refused policy, secret and member calls by its role on any device (#1395), where it used to hear
    // "not available on mobile": the reply is the coded refusal, and the card names the role, what it lacks and who can grant it.
    for (final (ability, en, pt) in [
      (
        'policy',
        'Your role on this crew is operator. To change the rules a crewmate works under you need the owner role. '
            'Ask the owner of the crew server.',
        'Seu papel neste crew é operador. Para alterar as regras sob as quais um crewmate trabalha você precisa do papel dono. '
            'Peça ao dono do crew server.',
      ),
      ('secrets', null, null),
      ('members', null, null),
    ]) {
      testWidgets(
        'an operator refused "$ability" is told the role, not "not available on mobile"',
        (t) async {
          await t.binding.setSurfaceSize(const Size(393, 10000));
          addTearDown(() => t.binding.setSurfaceSize(null));
          final reply = _wire('crew.member.forbidden', {
            'role': 'operator',
            'ability': ability,
          });
          for (final locale in [const Locale('en'), const Locale('pt', 'BR')]) {
            await t.pumpWidget(
              ProviderScope(
                overrides: [
                  macStorageProvider.overrideWithValue(DemoStorage([mac])),
                  transportFactoryProvider.overrideWithValue(
                    (d, _) async => _Refuses(reply),
                  ),
                ],
                child: MaterialApp(
                  key: ValueKey(locale),
                  theme: atlasTheme(),
                  locale: locale,
                  localizationsDelegates: atlasLocalizationsDelegates,
                  supportedLocales: AppLocalizations.supportedLocales,
                  home: const CrewScreen(),
                ),
              ),
            );
            for (var i = 0; i < 20; i++) {
              await t.pump(const Duration(milliseconds: 50));
            }
            final l = lookupAppLocalizations(locale);
            final said = hostRefusalText(l, _refusal(reply), where: 'Mac');
            expect(
              find.text(said),
              findsOneWidget,
              reason: '$ability ${locale.languageCode}',
            );
            expect(said, contains(roleWord(l, 'operator')));
            expect(said, contains(roleWord(l, 'owner')));
            expect(said, contains(abilityPhrase(l, ability)!));
            expect(said, isNot(contains('mobile')));
            expect(said, isNot(contains('crew.member')));
            if (en != null && pt != null && locale.languageCode == 'en') {
              expect(said, en);
            }
            if (en != null && pt != null && locale.languageCode == 'pt') {
              expect(said, pt);
            }
          }
        },
      );
    }

    for (final (name, locale, scale) in [
      ('English', const Locale('en'), 1.0),
      ('pt-BR', const Locale('pt', 'BR'), 1.0),
      ('pt-BR at the largest text', const Locale('pt', 'BR'), 3.0),
    ]) {
      testWidgets('each card says why in words ($name)', (t) async {
        await pump(t, locale, scale);
        final shown = [
          for (final w in t.widgetList<Text>(find.byType(Text)))
            if (w.data != null) w.data!,
          for (final w in t.widgetList<RichText>(find.byType(RichText)))
            w.text.toPlainText(),
        ].join(' | ');
        expect(shown, isNot(contains('forbidden')), reason: shown);
        expect(shown, isNot(contains('device.')), reason: shown);
        expect(shown, isNot(contains('crew.member')), reason: shown);
        final l = lookupAppLocalizations(locale);
        expect(
          find.text(
            hostRefusalText(
              l,
              _refusal(_wire('device.forbidden', {'scope': 'term_write'})),
              where: 'Studio',
            ),
          ),
          findsOneWidget,
          reason: shown,
        );
      });
    }
  });
}

/// A computer that answers `info` and then refuses everything with [reply].
class _Refuses implements Transport {
  _Refuses(this.reply);
  final Map<String, dynamic> reply;
  final _in = StreamController<String>.broadcast();

  @override
  Stream<String> get incomingLines => _in.stream;

  @override
  Future<void> close() async {
    if (!_in.isClosed) await _in.close();
  }

  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    final body = switch (m['cmd']) {
      'info' => {
        'ok': true,
        'data': {'proto': kAppProto},
      },
      'crew_servers' => {
        'ok': true,
        'data': {'servers': []},
      },
      _ => reply,
    };
    scheduleMicrotask(() {
      if (!_in.isClosed) _in.add(jsonEncode({'id': m['id'], ...body}));
    });
  }
}
