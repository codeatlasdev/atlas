import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/protocol/protocol_version.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/accounts/crewmate_accounts_section.dart';
import 'package:atlas_mobile/features/crew/accounts/engine_accounts_card.dart';
import 'package:atlas_mobile/features/crew/chat/action_card.dart';
import 'package:atlas_mobile/l10n/app_localizations.dart';

import 'support/demo_harness.dart';

// Several engine accounts on one crew server (#1266). The payloads are what a real hostd answered
// (`testdata/crew/crew_engine_accounts.json`, written by `engine_account_fixtures_are_real_payloads` in
// crates/atlas-host): a subscription and an API key, both at their plan limit, the card of a task that waits for one to
// come back, the account that carried a task and the key hostd refused. Only the connection is a fake, and it records what
// the phone sends.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
const _now = 1760000000;

Map<String, dynamic> _fx() => jsonDecode(
  File('../../testdata/crew/crew_engine_accounts.json').readAsStringSync(),
) as Map<String, dynamic>;

AppLocalizations get _en => lookupAppLocalizations(const Locale('en'));

/// A crew server: `crew_engine_status` is the real reply, `crew_engine_account_add` refuses the key the fixture refused.
class _Server implements Transport {
  _Server({this.refuseAdd = false});
  final bool refuseAdd;
  final sent = <Map<String, dynamic>>[];
  final _in = StreamController<String>.broadcast();
  @override
  Stream<String> get incomingLines => _in.stream;
  @override
  Future<void> close() => _in.close();
  @override
  Future<void> sendLine(String line) async {
    final m = jsonDecode(line) as Map<String, dynamic>;
    sent.add(m);
    Map<String, dynamic> reply;
    switch (m['cmd']) {
      case 'info':
        reply = {
          'ok': true,
          'data': {'proto': kAppProto},
        };
      case 'crew_engine_status':
        // The fixture's hold ends in 2025: the card judges it against the clock, so the hold ends in half an hour from now.
        final until = DateTime.now().millisecondsSinceEpoch ~/ 1000 + 1800;
        reply = {
          'ok': true,
          'data': jsonDecode(
            jsonEncode(_fx()['status']).replaceAll('1760001800', '$until'),
          ),
        };
      case 'crew_engine_account_add' when refuseAdd:
        final k = _fx()['key_refused'] as Map;
        reply = {
          'ok': false,
          'error': k['message'],
          'code': k['code'],
          'args': k['args'],
        };
      case 'crew_engine_account_add':
        reply = {'ok': true, 'data': _fx()['add_key']};
      default:
        reply = {'ok': true, 'data': <String, Object?>{}};
    }
    scheduleMicrotask(() => _in.add(jsonEncode({'id': m['id'], ...reply})));
  }

  List<Map<String, dynamic>> calls(String cmd) =>
      sent.where((m) => m['cmd'] == cmd).toList();
}

Future<void> _pump(WidgetTester t, _Server s, Widget child) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  await t.pumpWidget(
    demoWrap(
      Consumer(
        builder: (_, ref, _) {
          ref.watch(connectionNotifierProvider(_mac));
          return Scaffold(body: ListView(children: [child]));
        },
      ),
      const [_mac],
      transport: () => s,
    ),
  );
  await settle(t);
}

CrewmateEntry _crewmate({List<String>? accounts}) => CrewmateEntry.fromJson({
  'id': 'c1',
  'name': 'Ana',
  'role': 'r',
  'agent': 'claude',
  'approval': 'auto',
  'state': 'idle',
  'engine': {'kind': 'claude', 'accounts': ?accounts},
});

void main() {
  setUpAll(() => initializeDateFormatting('en'));
  group('the contract: what a real hostd answered', () {
    final claude = parseEngineStatus(_fx()['status'] as Map<String, dynamic>)
        .singleWhere((e) => e.engine == 'claude');

    test(
      'claude takes accounts: the default sign-in first, then the added ones',
      () {
        expect(claude.takesAccounts, isTrue);
        expect(claude.accounts.map((a) => a.id), [
          'default',
          'acc-work',
          'acc-key',
        ]);
        expect(claude.accounts.map((a) => a.isApiKey), [false, false, true]);
        expect(accountName(_en, claude.accounts[0]), 'Default sign-in');
        expect(accountName(_en, claude.accounts[1]), 'Work Claude');
      },
    );

    test('a held account says until when, and one whose hold ended is no longer at its limit', () {
      final held = claude.accounts[1];
      expect(held.atLimit(_now), isTrue);
      expect(
        accountStateText(_en, 'en', held, _now),
        startsWith('At its limit'),
      );
      expect(held.atLimit(held.holdUntil! + 1), isFalse);
    });

    test('a status from a server that knows no accounts has none', () {
      final old = parseEngineStatus({
        'engines': [
          {'engine': 'claude', 'state': 'signed_in'},
        ],
      });
      expect(old.single.takesAccounts, isFalse);
    });

    test('the card is one this build knows, with the earliest return and each account\'s own', () {
      final a = TaskAction.fromJson(_fx()['card'] as Map<String, dynamic>);
      expect(a.known, isTrue);
      expect(a.engine, 'claude');
      expect(a.limitUntil, greaterThan(_now));
      expect(a.limitedAccounts.map((x) => x.name), [
        'Work Claude',
        'API key 1',
      ]);
    });

    test('a task names the account that carried it; the default sign-in has no label', () {
      final t = CrewmateTask.fromJson({
        'id': 't',
        'ts': 1,
        'source': 'mobile',
        'prompt': 'p',
        'state': 'done',
        'run': {'account': _fx()['ran_on']},
      });
      expect(t.ranOn, 'Work Claude');
      expect(
        CrewmateTask.fromJson({
          'id': 't',
          'ts': 1,
          'source': 'mobile',
          'prompt': 'p',
          'run': {
            'account': {'id': 'default'},
          },
        }).ranOn,
        '',
      );
      expect(
        CrewmateTask.fromJson({
          'id': 't',
          'ts': 1,
          'source': 'mobile',
          'prompt': 'p',
        }).ranOn,
        isNull,
      );
    });

    test('the key hostd refused is worded from its code, never from its English message', () {
      final k = _fx()['key_refused'] as Map<String, dynamic>;
      final text = said(
        _en,
        accountRefusal(
          _en,
          HostRefusal(
            k['message'] as String,
            code: k['code'] as String,
            args: (k['args'] as Map).cast<String, dynamic>(),
          ),
        ),
      );
      expect(text, contains('401'));
      expect(text, isNot(k['message']));
    });

    test('a crewmate without a list tries every account in the server\'s order; its own list keeps its order', () {
      expect(accountPool(_crewmate(), claude.accounts), [
        'default',
        'acc-work',
        'acc-key',
      ]);
      expect(
        accountPool(
          _crewmate(accounts: ['acc-key', 'gone', 'default']),
          claude.accounts,
        ),
        ['acc-key', 'default'],
      );
      expect(
        accountsToSave(['default', 'acc-work', 'acc-key'], claude.accounts),
        isEmpty,
      );
      expect(
        accountsToSave(['acc-work', 'default', 'acc-key'], claude.accounts),
        ['acc-work', 'default', 'acc-key'],
      );
    });
  });

  testWidgets(
    'Crew settings lists the accounts of claude with the state of each, and removes one after asking',
    (t) async {
      final s = _Server();
      await _pump(t, s, const EngineAccountsCards(device: _mac));
      expect(find.text('Claude Code accounts'), findsOneWidget);
      expect(find.text('Default sign-in'), findsOneWidget);
      expect(find.text('Work Claude'), findsOneWidget);
      expect(find.text('API key 1'), findsOneWidget);
      expect(find.textContaining('At its limit'), findsWidgets);
      // The default sign-in cannot be removed here.
      expect(find.byKey(const Key('account-remove-default')), findsNothing);

      await t.tap(find.byKey(const Key('account-remove-acc-work')));
      await settle(t);
      expect(find.textContaining('Remove "Work Claude"?'), findsOneWidget);
      expect(
        s.calls('crew_engine_account_remove'),
        isEmpty,
        reason: 'asked first',
      );
      await t.tap(find.byKey(const Key('account-remove-confirm')));
      await settle(t);
      expect(s.calls('crew_engine_account_remove').single['args'], {
        'account': 'acc-work',
      });
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets(
    'a key the provider refuses stays in the sheet with hostd\'s reason, and nothing is added',
    (t) async {
      final s = _Server(refuseAdd: true);
      await _pump(t, s, const EngineAccountsCards(device: _mac));
      await t.tap(find.byKey(const Key('account-add-claude')));
      await settle(t);
      await t.enterText(find.byKey(const Key('account-label')), 'Bad key');
      await t.tap(find.text('API key').first);
      await settle(t);
      await t.enterText(
        find.byKey(const Key('account-key')),
        'sk-bad-0123456789abcdef',
      );
      await t.pumpAndSettle();
      await t.tap(find.byKey(const Key('account-submit')));
      await settle(t);
      expect(find.byKey(const Key('account-error')), findsOneWidget);
      expect(
        find.textContaining('refused that key (HTTP 401)'),
        findsOneWidget,
      );
      // The key went to hostd once, to be checked; the screen is still the sheet.
      expect(
        s.calls('crew_engine_account_add').single['args'],
        containsPair('api_key', 'sk-bad-0123456789abcdef'),
      );
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets(
    'a crewmate\'s accounts: moving one saves the new order through the crewmate\'s engine',
    (t) async {
      final s = _Server();
      await _pump(
        t,
        s,
        CrewmateAccountsSection(device: _mac, crewmate: _crewmate()),
      );
      expect(find.text('Accounts'), findsOneWidget);
      await t.tap(find.byKey(const Key('pool-down-default')));
      await settle(t);
      expect(s.calls('crewmate_update').single['args'], {
        'id': 'c1',
        'engine': {
          'kind': 'claude',
          'accounts': ['acc-work', 'default', 'acc-key'],
        },
      });
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );

  testWidgets(
    'the waiting card says when each plan is back, and Try now and Stop answer with the words hostd takes',
    (t) async {
      final s = _Server();
      await _pump(
        t,
        s,
        TaskActionCard(
          task: CrewmateTask.fromJson({
            'id': 't1',
            'ts': 1,
            'source': 'mobile',
            'prompt': 'p',
            'state': 'waiting_action',
            'action': _fx()['card'],
          }),
          device: _mac,
          crewmateId: 'c1',
        ),
      );
      expect(find.text('Waiting for a plan to come back'), findsOneWidget);
      expect(find.textContaining('Work Claude: back'), findsOneWidget);
      expect(find.textContaining('API key 1: back'), findsOneWidget);
      await t.tap(find.byKey(const Key('accounts-retry')));
      await settle(t);
      await t.tap(find.byKey(const Key('accounts-stop')));
      await settle(t);
      final answers = s.calls('crewmate_action_answer');
      expect(answers.map((m) => m['args']['value']), ['retry', 'stop']);
      await t.pumpWidget(const SizedBox());
      await settle(t);
    },
  );
}

String said(AppLocalizations l, Object error) =>
    Problem.brief(l, error).message;
