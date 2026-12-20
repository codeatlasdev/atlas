import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/invite_link.dart';
import 'package:atlas_mobile/core/protocol/invite_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/invite/join_invite.dart';

class FakeStorage extends MacStorage {
  FakeStorage([this.known = const []]) : super(storage: null);
  final List<MacDevice> known;
  final saved = <MacDevice>[];
  @override
  Future<String?> loadSecretKey() async => 'ab' * 32;
  @override
  Future<List<MacDevice>> loadDevices() async => known;
  @override
  Future<void> upsertDevice(MacDevice d) async => saved.add(d);
}

/// A crew server: answers each command with what [reply] says, the way hostd frames it.
class FakeServer implements Transport {
  FakeServer(this.reply, this.log);
  final Map<String, dynamic> Function(String cmd, Map args) reply;
  final List<String> log;
  final _lines = StreamController<String>.broadcast();
  @override
  Stream<String> get incomingLines => _lines.stream;
  @override
  Future<void> close() async {}
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map;
    log.add(m['cmd'] as String);
    Timer(
      Duration.zero,
      () => _lines.add(
        jsonEncode({
          'id': m['id'],
          ...reply(m['cmd'] as String, m['args'] as Map),
        }),
      ),
    );
  }
}

final link = InviteLink.parse(
  'atlas://crew/join?node=ab12&invite=ABCDEFGHJKMNPQRS&name=box',
);

const preview = {
  'id': 'i-1',
  'role': 'operator',
  'name': 'Luan',
  'note': 'Start with the api crewmate',
  'server': {'name': 'Ship', 'node_id': 'ab12'},
  'owner': {'name': 'Matheus', 'named': true},
  'invited_by': {'id': 'owner', 'name': 'Owner'},
  'can': ['see', 'task'],
  'cannot': ['secrets'],
  'crewmates': [
    {'id': 'c1', 'name': 'Ada', 'role': 'Reviews pull requests. More.'},
  ],
};

ProviderContainer rig(
  FakeStorage storage,
  Map<String, dynamic> Function(String, Map) reply,
  List<String> log,
) => ProviderContainer(
  overrides: [
    macStorageProvider.overrideWithValue(storage),
    transportFactoryProvider.overrideWithValue(
      (_, _) async => FakeServer(reply, log),
    ),
  ],
);

Future<void> settle(ProviderContainer c, bool Function(JoinState) done) async {
  for (var i = 0; i < 100 && !done(c.read(joinInviteProvider(link))); i++) {
    await Future<void>.delayed(const Duration(milliseconds: 5));
  }
}

void main() {
  test('the link opens on what the server says, and joining saves the server on this phone', () async {
    final storage = FakeStorage();
    final log = <String>[];
    final c = rig(storage, (cmd, args) {
      if (cmd == 'invite_preview') return {'ok': true, 'data': preview};
      expect(args['invite'], 'ABCDEFGHJKMNPQRS');
      expect(args['name'], 'Luan P.');
      expect(args['github'], 'luan-dev');
      return {'ok': true, 'data': {}};
    }, log);
    addTearDown(c.dispose);
    c.listen(joinInviteProvider(link), (_, _) {});
    await settle(c, (s) => s.step == JoinStep.ready);
    final ready = c.read(joinInviteProvider(link));
    expect(ready.preview!.who, 'Matheus');
    expect(ready.preview!.can, ['see', 'task']);
    expect(storage.saved, isEmpty, reason: 'a preview pairs nothing');

    await c
        .read(joinInviteProvider(link).notifier)
        .join(name: 'Luan P.', github: ' luan-dev ');
    expect(c.read(joinInviteProvider(link)).step, JoinStep.done);
    expect(storage.saved.map((d) => (d.nodeId, d.name)), [('ab12', 'Ship')]);
    expect(log, ['invite_preview', 'invite_redeem']);
  });

  test(
    'each ending is told apart and carries who to ask; Join is never reached',
    () async {
      for (final (code, problem) in [
        ('crew.invite.expired', InviteProblem.expired),
        ('crew.invite.used', InviteProblem.used),
        ('crew.invite.revoked', InviteProblem.revoked),
        ('crew.invite.locked', InviteProblem.locked),
      ]) {
        final c = rig(
          FakeStorage(),
          (_, _) => {
            'ok': false,
            'error': 'x',
            'code': code,
            'args': {'server': 'Ship', 'owner': 'Matheus'},
          },
          [],
        );
        c.listen(joinInviteProvider(link), (_, _) {});
        await settle(c, (s) => s.step == JoinStep.ended);
        final s = c.read(joinInviteProvider(link));
        expect(s.refusal!.problem, problem);
        expect(s.refusal!.owner, 'Matheus');
        expect(s.refusal!.ended, isTrue);
        c.dispose();
      }
    },
  );

  test(
    'a server that does not answer keeps the invite, and Retry reads it again',
    () async {
      var up = false;
      final c = ProviderContainer(
        overrides: [
          macStorageProvider.overrideWithValue(FakeStorage()),
          transportFactoryProvider.overrideWithValue((_, _) async {
            if (!up) throw Exception('no answer within 15s');
            return FakeServer((_, _) => {'ok': true, 'data': preview}, []);
          }),
        ],
      );
      addTearDown(c.dispose);
      c.listen(joinInviteProvider(link), (_, _) {});
      await settle(c, (s) => s.step == JoinStep.unreachable);
      up = true;
      await c.read(joinInviteProvider(link).notifier).load();
      expect(c.read(joinInviteProvider(link)).step, JoinStep.ready);
    },
  );

  test('a GitHub login the server cannot check stays next to its field and spends nothing', () async {
    final storage = FakeStorage();
    final c = rig(storage, (cmd, _) {
      if (cmd == 'invite_preview') return {'ok': true, 'data': preview};
      return {
        'ok': false,
        'error': 'no such account',
        'code': 'crew.invite.github',
        'args': {'login': 'nobody', 'why': 'unknown'},
      };
    }, []);
    addTearDown(c.dispose);
    c.listen(joinInviteProvider(link), (_, _) {});
    await settle(c, (s) => s.step == JoinStep.ready);
    await c
        .read(joinInviteProvider(link).notifier)
        .join(name: 'Luan', github: 'nobody');
    final s = c.read(joinInviteProvider(link));
    expect(s.step, JoinStep.ready);
    expect(s.githubProblem, InviteProblem.githubUnknown);
    expect(storage.saved, isEmpty);
  });

  test('a server this phone already has is not asked, and a link from a newer app says to update first', () async {
    final log = <String>[];
    final c = rig(
      FakeStorage([const MacDevice(nodeId: 'ab12', name: 'Ship')]),
      (_, _) => {'ok': true, 'data': preview},
      log,
    );
    addTearDown(c.dispose);
    c.listen(joinInviteProvider(link), (_, _) {});
    await settle(c, (s) => s.step == JoinStep.already);
    expect(log, isEmpty, reason: 'the invite stays valid for someone else');

    final newer = InviteLink.parse('atlas://crew/join?node=ab&invite=X&v=9');
    final n = rig(FakeStorage(), (_, _) => {'ok': true, 'data': preview}, log);
    addTearDown(n.dispose);
    n.listen(joinInviteProvider(newer), (_, _) {});
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(n.read(joinInviteProvider(newer)).step, JoinStep.newer);
    expect(log, isEmpty);
  });

  Future<void> show(WidgetTester t, ProviderContainer c, Locale locale) async {
    // The fake server answers on real timers: read the invite in the real zone, then paint what it said.
    await t.runAsync(() async {
      c.listen(joinInviteProvider(link), (_, _) {});
      await settle(c, (s) => s.step != JoinStep.loading);
    });
    await t.pumpWidget(
      UncontrolledProviderScope(
        container: c,
        child: MaterialApp(
          theme: atlasTheme(),
          locale: locale,
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: JoinInviteScreen(link: link),
        ),
      ),
    );
    await t.pump(const Duration(milliseconds: 300));
  }

  testWidgets(
    'an ended invite is one statement and one next step, and an owner with no name is the owner of the server',
    (t) async {
      final c = rig(
        FakeStorage(),
        (_, _) => {
          'ok': false,
          'error': 'x',
          'code': 'crew.invite.revoked',
          'args': {'server': 'Ship'},
        },
        [],
      );
      addTearDown(c.dispose);
      await show(t, c, const Locale('en'));
      expect(find.text('This invite was revoked'), findsOneWidget);
      expect(
        find.text('Ask the owner of Ship for a new invite.'),
        findsOneWidget,
      );
      expect(find.textContaining('Owner'), findsNothing);
      await t.pumpWidget(const SizedBox());
    },
  );

  testWidgets(
    'the ready screen names an owner who gave no name by the server, and says what the role cannot do in plain Portuguese',
    (t) async {
      final c = rig(
        FakeStorage(),
        (_, _) => {
          'ok': true,
          'data': {
            ...preview,
            'owner': {'name': 'Owner', 'named': false},
            'cannot': ['rails', 'policy', 'bypass', 'secrets', 'budgets'],
          },
        },
        [],
      );
      addTearDown(c.dispose);
      await show(t, c, const Locale('pt'));
      expect(
        find.text('O dono de Ship convidou você como operador'),
        findsOneWidget,
      );
      expect(
        find.text('• mudar o que os crewmates podem fazer por conta própria'),
        findsOneWidget,
      );
      expect(find.text('• gerenciar segredos e orçamentos'), findsOneWidget);
      expect(
        find.textContaining(RegExp('rail|bypass|Owner', caseSensitive: false)),
        findsNothing,
      );
      await t.pumpWidget(const SizedBox());
    },
  );
}
