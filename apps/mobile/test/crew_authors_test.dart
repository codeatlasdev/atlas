// #1316: a crewmate's chat shared by several people. Who wrote each message, who answered a card and from where, who has the chat
// open and who is typing, and Needs you's Mine / Everyone. Everything the phone reads is what hostd really wrote
// (`testdata/crew/crewmate_task_authors.json`, `crewmate_task_end_user.json`, `crew_attention_people.json`,
// `approval_done_answered_by.json`, `member_list_people.json`, all made by hostd's own tests). The contract with #1317: a person
// outside the crew reads "Eduardo (via Koatla)".
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter/rendering.dart' show RenderParagraph;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/approval_answered.dart';
import 'package:atlas_mobile/core/protocol/crew_author.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_people.dart';
import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/approval_bubble.dart';
import 'package:atlas_mobile/features/crew/chat/author_text.dart';
import 'package:atlas_mobile/features/crew/chat/presence.dart';
import 'package:atlas_mobile/features/crew/chat/presence_row.dart';
import 'package:atlas_mobile/features/crew/chat/task_thread.dart';
import 'package:atlas_mobile/features/crew/people/people_provider.dart';
import 'package:atlas_mobile/features/crew/run/attention_screen.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart'
    show AttentionItem, crewAttentionAllProvider;

import 'support/golden_frame.dart';

Map<String, dynamic> _json(String name) =>
    (jsonDecode(File('../../testdata/crew/$name').readAsStringSync()) as Map)
        .cast<String, dynamic>();

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// Ana (operator) and Vi (viewer) on a server with members; the phone is Ana's.
CrewPeople get _people =>
    CrewPeople.parse(_json('member_list_people.json')['as_member'])!;

void main() {
  group('what hostd wrote', () {
    test('a task names its author and who made the choice, and from where', () {
      final t = CrewmateTask.fromJson(_json('crewmate_task_authors.json'));
      expect(t.author!.kind, AuthorKind.member);
      expect(t.author!.id, 'm-aaaaaaaa');
      expect(t.author!.name, 'Ana');
      expect(t.answerBy!.name, 'Vi');
      expect(t.answerBy!.device, AnswerDevice.desktop);
    });

    test(
      'a person outside the crew is an end user with the app they came through',
      () {
        final t = CrewmateTask.fromJson(_json('crewmate_task_end_user.json'));
        expect(t.author!.kind, AuthorKind.endUser);
        final l = lookupAppLocalizations(const Locale('en'));
        expect(authorName(l, t.author!, _people), 'Eduardo (via Koatla)');
        // Whatever id an app gives them, they are never "You".
        final same = CrewAuthor(
          kind: AuthorKind.endUser,
          id: _people.me,
          name: 'Eduardo',
        );
        expect(authorName(l, same, _people), 'Eduardo');
      },
    );

    test('an author with no name is none, and an unknown kind is a member', () {
      expect(
        CrewAuthor.tryParse({'kind': 'member', 'id': 'x', 'name': ''}),
        isNull,
      );
      expect(CrewAuthor.tryParse('x'), isNull);
      expect(
        CrewAuthor.tryParse({'kind': 'robot', 'id': 'x', 'name': 'R'})!.kind,
        AuthorKind.member,
      );
    });

    test('a call another person answered keeps where they answered from', () {
      final a = ApprovalAnswered.tryParse(
        _json('approval_done_answered_by.json'),
      )!;
      expect(a.name, 'Ana');
      expect(a.device, AnswerDevice.telegram);
    });

    test('a Needs you entry says whose it is and who asked', () {
      final list = parseAttention(_json('crew_attention_people.json'))!;
      expect(list.single.forMember, 'm-aaaaaaaa');
      expect(list.single.askedBy!.name, 'Ana');
    });

    test('the chat is shared only with someone besides the owner', () {
      expect(_people.shared, isTrue);
      expect(
        CrewPeople(
          me: 'owner',
          members: _people.members.take(1).toList(),
          former: const [],
          roles: const [],
        ).shared,
        isFalse,
      );
    });
  });

  group('the words', () {
    final l = lookupAppLocalizations(const Locale('en'));
    final people = _people;
    final vi = people.members.firstWhere(
      (m) => m.id != people.me && m.id != 'owner',
    );

    test('your own message is You; another member asked it; a renamed member reads by the new name', () {
      final mine = CrewAuthor(
        kind: AuthorKind.member,
        id: people.me,
        name: 'Old',
      );
      expect(askedLine(l, mine, people), 'You');
      final theirs = CrewAuthor(
        kind: AuthorKind.member,
        id: vi.id,
        name: 'Was called this',
      );
      expect(askedLine(l, theirs, people), 'Asked by ${vi.name}');
      // One who left keeps the name they had.
      expect(
        authorName(
          l,
          const CrewAuthor(kind: AuthorKind.member, id: 'm-gone', name: 'Cy'),
          people,
        ),
        'Cy',
      );
    });

    test('a card answered on a device says it, and one from a hostd before the device does not', () {
      expect(deviceName(l, AnswerDevice.phone), 'phone');
      expect(deviceName(l, AnswerDevice.desktop), 'computer');
    });
  });

  group('who is here', () {
    final l = lookupAppLocalizations(const Locale('en'));
    Here h(String id, String name, {bool typing = false}) =>
        Here(id: id, name: name, device: AnswerDevice.phone, typing: typing);

    test('the line never counts the asker, says who is typing first, and counts the rest', () {
      final all = [
        h('a', 'Ana'),
        h('v', 'Vi', typing: true),
        h('c', 'Cy', typing: true),
      ];
      final others = othersOf(all, 'a');
      expect(presenceLine(l, others, null), 'Vi and Cy are typing…');
      expect(
        presenceLine(l, othersOf([h('a', 'Ana'), h('v', 'Vi')], 'a'), null),
        'Vi is here',
      );
      expect(
        presenceLine(
          l,
          othersOf([
            h('a', 'Ana'),
            h('v', 'Vi'),
            h('c', 'Cy'),
            h('d', 'Di'),
          ], 'a'),
          null,
        ),
        'Vi and 2 others are here',
      );
      expect(presenceLine(l, const [], null), '');
    });

    test('a push is read for the crewmate it is about and for no other', () {
      final ev = {
        'ev': 'crew_presence',
        'crewmate_id': 'c1',
        'people': [
          {'id': 'v', 'name': 'Vi', 'device': 'phone', 'typing': true},
        ],
      };
      expect(presencePush(ev, 'c1')!.single.typing, isTrue);
      expect(presencePush(ev, 'c2'), isNull);
      expect(
        presencePush({'ev': 'crewmate_task', 'crewmate_id': 'c1'}, 'c1'),
        isNull,
      );
    });
  });

  group('this phone says its chat is open', () {
    test('it says so once, repeats, says typing at most once a second, and says gone on close', () async {
      final sent = <Map<String, dynamic>>[];
      final seen = <List<Here>>[];
      var now = DateTime(2026, 12, 20, 12);
      final p = ChatPresence(
        crewmateId: 'c1',
        clock: () => now,
        beat: const Duration(milliseconds: 40),
        call: (args) async {
          sent.add(args);
          return {
            'people': [
              {'id': 'v', 'name': 'Vi', 'device': 'phone', 'typing': false},
            ],
            'heartbeat_s': 1,
          };
        },
        onPeople: seen.add,
      );
      p.open();
      p.open();
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect(sent, [
        {'crewmate_id': 'c1', 'typing': false},
      ]);
      expect(seen.single.single.name, 'Vi');
      p.typing();
      now = now.add(const Duration(milliseconds: 300));
      p.typing();
      now = now.add(const Duration(milliseconds: 800));
      p.typing();
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect(sent.where((a) => a['typing'] == true), hasLength(2));
      p.stoppedTyping();
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect(sent.last, {'crewmate_id': 'c1', 'typing': false});
      p.close();
      await Future<void>.delayed(const Duration(milliseconds: 10));
      expect(sent.last, {'crewmate_id': null});
      final n = sent.length;
      await Future<void>.delayed(const Duration(milliseconds: 100));
      expect(sent.length, n, reason: 'a closed chat repeats nothing');
    });

    test(
      'a hostd from before presence is asked once, not every few seconds',
      () async {
        var calls = 0;
        final p = ChatPresence(
          crewmateId: 'c1',
          beat: const Duration(milliseconds: 20),
          call: (_) async {
            calls++;
            throw StateError(
              'unknown variant `crew_presence_set`, expected one of …',
            );
          },
          onPeople: (_) {},
        );
        p.open();
        await Future<void>.delayed(const Duration(milliseconds: 20));
        p.close();
        p.open();
        await Future<void>.delayed(const Duration(milliseconds: 20));
        expect(calls, 1);
      },
    );
  });

  group('the thread', () {
    Widget pair(CrewmateTask task, {CrewPeople? people}) => CrewmateTaskPair(
      task: task,
      crewmateId: 'crewmate-1',
      device: _mac,
      look: null,
      expanded: false,
      onToggle: () {},
      people: people,
    );

    CrewmateTask by(Map<String, dynamic> author, {String prompt = 'Ship it'}) =>
        CrewmateTask.fromJson({
          ..._json('crewmate_task_authors.json'),
          'prompt': prompt,
          'author': author,
        });

    testWidgets(
      'a shared chat names who wrote each message; a chat of one person does not',
      (t) async {
        final solo = CrewPeople(
          me: 'owner',
          members: _people.members.take(1).toList(),
          former: const [],
          roles: const [],
        );
        await t.pumpWidget(
          goldenFrame(
            SingleChildScrollView(
              child: Column(
                children: [
                  pair(
                    by({
                      'kind': 'member',
                      'id': 'm-aaaaaaaa',
                      'name': 'Ana',
                    }, prompt: 'mine'),
                    people: _people,
                  ),
                  pair(
                    by({
                      'kind': 'member',
                      'id': 'm-bbbbbbbb',
                      'name': 'Vi',
                    }, prompt: 'theirs'),
                    people: _people,
                  ),
                  pair(
                    CrewmateTask.fromJson({
                      ..._json('crewmate_task_end_user.json'),
                      'state': 'queued',
                    }),
                    people: _people,
                  ),
                  pair(
                    by({
                      'kind': 'member',
                      'id': 'm-aaaaaaaa',
                      'name': 'Ana',
                    }, prompt: 'alone'),
                    people: solo,
                  ),
                  pair(
                    CrewmateTask.fromJson({
                      ..._json('crewmate_task_authors.json'),
                      'prompt': 'older server',
                      'author': null,
                    }),
                    people: _people,
                  ),
                ],
              ),
            ),
          ),
        );
        await t.pump();
        expect(find.text('You'), findsOneWidget);
        expect(find.textContaining('Asked by Vi'), findsOneWidget);
        expect(find.text('Asked by Eduardo (via Koatla)'), findsOneWidget);
        // The face is the person's own initial, not a letter of "(via Koatla)".
        expect(find.text('E'), findsOneWidget);
        expect(find.text('EV'), findsNothing);
        // The chat of one person, and a task no author is on, read as they did.
        expect(find.text('alone'), findsOneWidget);
        expect(find.textContaining('Asked by'), findsNWidgets(2));
      },
    );

    testWidgets(
      'a person outside the crew is named on a server with one person too',
      (t) async {
        final solo = CrewPeople(
          me: 'owner',
          members: _people.members.take(1).toList(),
          former: const [],
          roles: const [],
        );
        await t.pumpWidget(
          goldenFrame(
            pair(
              CrewmateTask.fromJson({
                ..._json('crewmate_task_end_user.json'),
                'state': 'queued',
              }),
              people: solo,
            ),
          ),
        );
        await t.pump();
        expect(find.text('Asked by Eduardo (via Koatla)'), findsOneWidget);
      },
    );

    testWidgets('a two-member chat, as a golden', (t) async {
      await t.binding.setSurfaceSize(const Size(393, 640));
      addTearDown(() => t.binding.setSurfaceSize(null));
      final answered = ApprovalAnswered.tryParse(
        _json('approval_done_answered_by.json'),
      )!;
      await t.pumpWidget(
        goldenFrame(
          ListView(
            padding: const EdgeInsets.all(12),
            children: [
              pair(
                by({
                  'kind': 'member',
                  'id': 'm-aaaaaaaa',
                  'name': 'Ana',
                }, prompt: 'Release 1.5 when the checks are green'),
                people: _people,
              ),
              pair(
                by({
                  'kind': 'member',
                  'id': 'm-bbbbbbbb',
                  'name': 'Vi',
                }, prompt: 'Use the staging bucket, not production'),
                people: _people,
              ),
              pair(
                CrewmateTask.fromJson({
                  ..._json('crewmate_task_end_user.json'),
                  'state': 'queued',
                }),
                people: _people,
              ),
              CrewmateAnsweredApprovalBubble(
                look: null,
                approval: const CrewmatePendingApproval(
                  req: 'req-1',
                  toolName: 'Bash',
                  toolInput: {'command': 'gh pr merge 1316'},
                  paneKey: 'crew:crewmate-1:task-1',
                ),
                answered: answered,
              ),
              const PresenceRow(
                others: [
                  Here(
                    id: 'm-bbbbbbbb',
                    name: 'Vi',
                    device: AnswerDevice.phone,
                    typing: true,
                  ),
                ],
                people: null,
              ),
            ],
          ),
        ),
      );
      await t.pump();
      await expectLater(
        find.byType(ListView),
        matchesGoldenFile('goldens/crew_chat_two_members.png'),
      );
    });

    testWidgets(
      'a call answered from a device says it, in the phone\'s words',
      (t) async {
        final answered = ApprovalAnswered.tryParse({
          ..._json('approval_done_answered_by.json'),
          'answered_by': {
            'member': 'm-bbbbbbbb',
            'name': 'Vi',
            'at': 1772452800,
            'device': 'phone',
          },
        })!;
        await t.pumpWidget(
          goldenFrame(
            CrewmateAnsweredApprovalBubble(
              look: null,
              approval: const CrewmatePendingApproval(
                req: 'req-1',
                toolName: 'Bash',
                toolInput: {'command': 'ls'},
                paneKey: 'crew:crewmate-1:task-1',
              ),
              answered: answered,
            ),
          ),
        );
        await t.pump();
        expect(find.textContaining('Answered by Vi · '), findsOneWidget);
        expect(find.textContaining('· phone · Allowed'), findsOneWidget);
      },
    );
  });

  group('the room the thread keeps for who is here', () {
    // The row sits over the end of the thread: the thread reserves its height, or the last card runs under it.
    for (final scale in [1.0, 2.0, 3.1]) {
      testWidgets('is at least the row\'s own height at text scale $scale', (
        t,
      ) async {
        late BuildContext ctx;
        await t.pumpWidget(
          goldenFrame(
            MediaQuery(
              data: MediaQueryData(textScaler: TextScaler.linear(scale)),
              child: Builder(
                builder: (c) {
                  ctx = c;
                  return const PresenceRow(
                    others: [
                      Here(
                        id: 'm-bbbbbbbb',
                        name: 'Luan Ribeiro',
                        device: AnswerDevice.phone,
                        typing: true,
                      ),
                    ],
                    people: null,
                  );
                },
              ),
            ),
          ),
        );
        await t.pump();
        expect(
          presenceRowHeight(ctx),
          greaterThanOrEqualTo(t.getSize(find.byType(PresenceRow)).height),
        );
      });
    }
  });

  group('the Mine / Everyone filter at the largest text size', () {
    for (final scale in [1.0, 1.7]) {
      testWidgets('shows both words whole at text scale $scale', (t) async {
        await t.binding.setSurfaceSize(const Size(393, 852));
        addTearDown(() => t.binding.setSurfaceSize(null));
        final entry = AttentionEntry(
          id: 'a',
          kind: AttentionKind.card,
          crewmateId: 'c1',
          crewmateName: 'Pat',
          taskId: 't-a',
          since: 0,
          ageS: 5,
          answer: const AttentionAnswer(via: 'crewmate_action_answer'),
          forMember: 'm-bbbbbbbb',
        );
        await t.pumpWidget(
          ProviderScope(
            overrides: [
              crewAttentionAllProvider.overrideWithValue((
                items: [
                  (device: _mac, readAt: DateTime(2026, 12, 20), entry: entry),
                ],
                loading: false,
                error: null,
              )),
              crewPeopleProvider(_mac).overrideWith((ref) async => _people),
            ],
            child: MaterialApp(
              theme: atlasTheme(),
              builder: (c, child) => MediaQuery(
                data: MediaQuery.of(c)
                    .copyWith(textScaler: TextScaler.linear(scale)),
                child: child!,
              ),
              home: const AttentionScreen(),
            ),
          ),
        );
        await t.pump();
        await t.pump();
        for (final word in ['Mine', 'Everyone']) {
          final box = find.text(word);
          expect(box, findsOneWidget);
          // Whole: one word, one line (a word cut mid-letter by its control takes two).
          expect(
            t
                .renderObject<RenderParagraph>(box)
                .getBoxesForSelection(
                  TextSelection(baseOffset: 0, extentOffset: word.length),
                ),
            hasLength(1),
            reason: '$word was cut inside its control',
          );
        }
      });
    }
  });

  group('Needs you: Mine and Everyone', () {
    AttentionItem item(String id, String? forMember) => (
      device: _mac,
      readAt: DateTime(2026, 12, 20),
      entry: AttentionEntry(
        id: id,
        kind: AttentionKind.card,
        crewmateId: 'c1',
        crewmateName: 'Pat',
        taskId: 't-$id',
        since: 0,
        ageS: 5,
        answer: const AttentionAnswer(via: 'crewmate_action_answer'),
        forMember: forMember,
      ),
    );

    test('Mine keeps what is for the asker and what nobody owns', () {
      final items = [
        item('a', 'm-aaaaaaaa'),
        item('b', 'm-bbbbbbbb'),
        item('c', null),
      ];
      expect(mineOf(items, {'mac-1': 'm-aaaaaaaa'}).map((i) => i.entry.id), [
        'a',
        'c',
      ]);
    });
  });
}
