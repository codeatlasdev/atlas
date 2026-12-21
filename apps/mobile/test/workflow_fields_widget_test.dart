import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:flutter/widgets.dart' show RichText, TextSpan, InlineSpan;
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/crew/automation_editor/automation_draft.dart';
import 'package:atlas_mobile/features/crew/automation_editor/source_fields.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/automations.rs): the reply of
// `crewmate_list` for a crewmate whose automations watch `workflow_run` and `deployment_status`.
Map<String, dynamic> _json(String id) =>
    (((jsonDecode(
                  File('../../testdata/crew/trigger_workflow_events.json')
                      .readAsStringSync(),
                ) as Map)['triggers']
                as List)
            .cast<Map<String, dynamic>>())
        .firstWhere((j) => j['id'] == id);

Trigger _trigger(String id) => Trigger.fromJson(_json(id));

void main() {
  final l = lookupAppLocalizations(const Locale('en'));

  Future<AutomationDraft> pump(
    WidgetTester t,
    AutomationDraft Function() make,
  ) async {
    final d = make();
    addTearDown(d.dispose);
    await t.binding.setSurfaceSize(const Size(393, 852));
    addTearDown(() => t.binding.setSurfaceSize(null));
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) => SingleChildScrollView(
              child: GithubFields(draft: d, onChanged: () => setState(() {})),
            ),
          ),
        ),
      ),
    );
    return d;
  }

  AutomationDraft fresh() => AutomationDraft(null)
    ..kind = AutomationKind.github
    ..githubEvents.clear()
    ..githubRepo.text = 'o/r';

  group('editing an automation of a deploy or a workflow', () {
    test(
      'every one hostd stored goes back as it was when nothing is edited',
      () {
        final all =
            (jsonDecode(
                  File('../../testdata/crew/trigger_workflow_events.json')
                      .readAsStringSync(),
                ) as Map)['triggers']
                as List;
        for (final j in all.cast<Map<String, dynamic>>()) {
          final d = AutomationDraft(Trigger.fromJson(j));
          addTearDown(d.dispose);
          expect(d.valid, isTrue, reason: '${j['id']}');
          expect(
            d.toTrigger().toJson()['kind'],
            j['kind'],
            reason: '${j['id']}',
          );
        }
      },
    );

    test('an edit keeps what the sheet has no control for', () {
      final d = AutomationDraft(_trigger('broken-deploy'));
      addTearDown(d.dispose);
      d.githubRules[2].value.text = 'failure';
      final kind = d.toTrigger().toJson()['kind'] as Map;
      expect(kind['authors'], ['owner', 'member']);
      expect(kind['allow_auto'], true);
      expect((kind['filters'] as List)[2], {
        'field': 'conclusion',
        'op': 'is_one_of',
        'value': ['failure'],
      });
    });
  });

  group('the sheet', () {
    testWidgets('lists both events, ticked for an automation that has them', (
      t,
    ) async {
      await pump(t, () => AutomationDraft(_trigger('plain')));
      final run = tester(t, l.mobile_crew_filters_event_workflow_run);
      final deploy = tester(t, l.mobile_crew_filters_event_deployment_status);
      expect(run.selected, isTrue);
      expect(deploy.selected, isTrue);
      expect(tester(t, 'Issue opened').selected, isFalse);
    });

    testWidgets('says that, with no rule, only success starts a task', (
      t,
    ) async {
      final d = await pump(t, fresh);
      expect(
        find.text(l.mobile_crew_filters_workflow_hint, findRichText: true),
        findsNothing,
      );

      await t.tap(find.text(l.mobile_crew_filters_event_workflow_run));
      await t.pump();
      expect(d.githubEvents, contains('workflow_run'));
      expect(
        find.textContaining('only a run that ended with', findRichText: true),
        findsOneWidget,
      );
      expect(
        find.textContaining('only a deploy that succeeded', findRichText: true),
        findsNothing,
      );

      await t.tap(find.text(l.mobile_crew_filters_event_deployment_status));
      await t.pump();
      expect(
        find.textContaining('only a deploy that succeeded', findRichText: true),
        findsOneWidget,
      );
    });

    testWidgets(
      'a Conclusion rule replaces the default and the sheet says so',
      (t) async {
        await pump(t, () => AutomationDraft(_trigger('broken-deploy')));
        expect(
          find.textContaining(
            l.mobile_crew_filters_workflow_replaced,
            findRichText: true,
          ),
          findsOneWidget,
        );
        expect(
          find.textContaining(
            l.mobile_crew_filters_deployment_replaced,
            findRichText: true,
          ),
          findsOneWidget,
        );
        expect(
          find.textContaining('only a run that ended with', findRichText: true),
          findsNothing,
        );
      },
    );

    testWidgets('a new rule of a workflow automation starts on the workflow', (
      t,
    ) async {
      final d = await pump(t, fresh);
      await t.tap(find.text(l.mobile_crew_filters_event_workflow_run));
      await t.pump();
      await t.ensureVisible(find.text(l.mobile_crew_filters_add));
      await t.tap(find.text(l.mobile_crew_filters_add));
      await t.pump();
      expect(d.githubRules.single.field, 'workflow');
      expect(d.githubRules.single.op, 'is_one_of');

      await t.enterText(find.byType(TextField).last, 'deploy.yml');
      expect(d.toTrigger().toJson()['kind']['filters'], [
        {
          'field': 'workflow',
          'op': 'is_one_of',
          'value': ['deploy.yml'],
        },
      ]);
    });
  });

  group('GitHub\'s literal values in Portuguese', () {
    // The spans of every RichText on the sheet: (text, drawn in the mono face).
    List<(String, bool)> spans(WidgetTester t) {
      final out = <(String, bool)>[];
      void walk(InlineSpan s) {
        if (s is TextSpan) {
          if (s.text != null) {
            out.add((s.text!, s.style?.fontFamily == monoFamily));
          }
          s.children?.forEach(walk);
        }
      }

      for (final r in t.widgetList<RichText>(find.byType(RichText))) {
        walk(r.text);
      }
      return out;
    }

    Future<void> pumpPt(WidgetTester t, AutomationDraft d) async {
      addTearDown(d.dispose);
      await t.binding.setSurfaceSize(const Size(393, 852));
      addTearDown(() => t.binding.setSurfaceSize(null));
      await t.pumpWidget(
        MaterialApp(
          theme: atlasTheme(),
          locale: const Locale('pt'),
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) => SingleChildScrollView(
                child: GithubFields(draft: d, onChanged: () => setState(() {})),
              ),
            ),
          ),
        ),
      );
    }

    testWidgets(
      'the hint names success and failure as code, the rest is Portuguese',
      (t) async {
        final d = fresh()
          ..githubEvents.addAll(['workflow_run', 'deployment_status']);
        await pumpPt(t, d);
        final all = spans(t);
        final mono = all.where((s) => s.$2).map((s) => s.$1).toList();
        expect(mono, containsAll(['success', 'failure']));
        final prose = all.where((s) => !s.$2).map((s) => s.$1).join();
        expect(prose, contains('só uma execução que terminou com '));
        expect(prose, contains('Sem uma regra de Estado'));
        // Out of the code spans no English word of GitHub's is left in the sentence.
        expect(
          RegExp(r'\b(success|failure)\b').hasMatch(prose),
          isFalse,
          reason: prose,
        );
      },
    );

    testWidgets('the value hints are GitHub\'s words in the mono face', (
      t,
    ) async {
      final d = AutomationDraft(_trigger('broken-deploy'));
      await pumpPt(t, d);
      for (final hint in [
        'success, failure, cancelled',
        'production',
        'success, failure, error',
      ]) {
        final field = t
            .widgetList<TextField>(find.byType(TextField))
            .where((f) => f.decoration?.hintText == hint)
            .single;
        expect(field.decoration!.hintStyle?.fontFamily, monoFamily);
      }
    });
  });

  testWidgets(
    'the rule pickers fit the sheet at the largest text size in Portuguese',
    (t) async {
      final d = AutomationDraft(_trigger('broken-deploy'));
      addTearDown(d.dispose);
      await t.binding.setSurfaceSize(const Size(393, 852));
      addTearDown(() => t.binding.setSurfaceSize(null));
      await t.pumpWidget(
        MaterialApp(
          theme: atlasTheme(),
          locale: const Locale('pt'),
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: const TextScaler.linear(3.1)),
            child: child!,
          ),
          home: Scaffold(
            body: SingleChildScrollView(
              child: GithubFields(draft: d, onChanged: () {}),
            ),
          ),
        ),
      );
      await t.pump();
      // A RenderFlex overflow is reported as a framework error, which fails the test.
      expect(t.takeException(), isNull);
      expect(find.text('Ambiente'), findsOneWidget);
    },
  );

  test('the fields of an event are offered only while it is picked', () {
    final issue = fresh()..githubEvents.add('issue_opened');
    addTearDown(issue.dispose);
    final off = issue.ruleFieldsFor('labels');
    for (final f in ['workflow', 'conclusion', 'environment', 'state']) {
      expect(off, isNot(contains(f)));
    }

    final run = fresh()..githubEvents.add('workflow_run');
    addTearDown(run.dispose);
    expect(
      run.ruleFieldsFor('labels'),
      containsAll(['workflow', 'conclusion']),
    );
    expect(run.ruleFieldsFor('labels'), isNot(contains('environment')));

    final deploy = fresh()..githubEvents.add('deployment_status');
    addTearDown(deploy.dispose);
    expect(
      deploy.ruleFieldsFor('labels'),
      containsAll(['environment', 'state']),
    );
    expect(deploy.ruleFieldsFor('labels'), isNot(contains('workflow')));

    // A rule the automation has keeps its field editable even after the event is unpicked.
    final kept = AutomationDraft(_trigger('after-deploy'))
      ..githubEvents.remove('workflow_run');
    addTearDown(kept.dispose);
    expect(kept.ruleFieldsFor('workflow'), contains('workflow'));
  });
}

/// The chip of an event by its label.
FilterChip tester(WidgetTester t, String label) => t.widget<FilterChip>(
  find.ancestor(of: find.text(label), matching: find.byType(FilterChip)),
);
