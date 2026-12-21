import 'dart:async';

import 'package:flutter/rendering.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart' show Space;
import 'package:atlas_mobile/features/crew/list/crew_screen.dart';
import 'package:atlas_mobile/features/crew/list/crewmate_row.dart';

import 'support/demo_harness.dart' show DemoStorage;
import 'support/layout_harness.dart';

// The tab title at the largest text size (#1259): with the server's controls on the title line, the title must keep
// its word whole ("Crew", never "Cr / ew"); when the controls leave it too little room they go under it.

/// The title's width minus the width of its longest word: negative when the word is broken inside ("Cr" / "ew").
double _roomForWord(WidgetTester t, String title) {
  final p = t.renderObject<RenderParagraph>(
    find.descendant(of: find.byType(TabTitle), matching: find.text(title)),
  );
  return p.size.width - p.getMinIntrinsicWidth(double.infinity);
}

void main() {
  testWidgets('controls that do not fit beside the title go under it', (
    t,
  ) async {
    await withPhone(
      t,
      size: const Size(390, 844),
      scale: 3.0,
      body: () async {
        await t.pumpWidget(
          appAround(
            Scaffold(
              body: TabTitle(
                'Crew',
                actions: [
                  for (var i = 0; i < 3; i++)
                    const SizedBox(width: 48, height: 48),
                ],
              ),
            ),
          ),
        );
        expect(_roomForWord(t, 'Crew'), greaterThanOrEqualTo(0));
        final title = t.getRect(find.text('Crew'));
        final first = t.getRect(find.byType(SizedBox).last);
        expect(first.top, greaterThanOrEqualTo(title.bottom));
      },
    );
  });

  testWidgets('controls that fit stay on the title line, at its end', (
    t,
  ) async {
    await withPhone(
      t,
      size: const Size(390, 844),
      scale: 1.0,
      body: () async {
        await t.pumpWidget(
          appAround(
            const Scaffold(
              body: TabTitle(
                'Crew',
                actions: [SizedBox(width: 48, height: 48)],
              ),
            ),
          ),
        );
        final title = t.getRect(find.text('Crew'));
        final control = t.getRect(find.byType(SizedBox).last);
        expect(control.center.dy, closeTo(title.center.dy, 1));
        expect(control.right, 390 - Space.sm);
      },
    );
  });

  testWidgets('the Crew tab keeps its title whole at the largest text size', (
    t,
  ) async {
    await withPhone(
      t,
      size: const Size(390, 844),
      scale: 3.0,
      body: () async {
        final dialled = <Transport>[];
        await t.pumpWidget(
          appAround(
            const CrewScreen(),
            (app) => ProviderScope(
              overrides: [
                macStorageProvider.overrideWithValue(DemoStorage([demoDevice])),
                transportFactoryProvider.overrideWithValue((d, _) async {
                  final c = demoTransport();
                  dialled.add(c);
                  return c;
                }),
              ],
              child: app,
            ),
          ),
        );
        await settle(t, 3000);
        expect(_roomForWord(t, 'Crew'), greaterThanOrEqualTo(0));
        await t.pumpWidget(const SizedBox());
        for (final c in dialled) {
          unawaited(c.close());
        }
        await settle(t, 3500);
      },
    );
  });

  // The first mate's row at the largest text size: its badge, the status badge and the time beside a name that is
  // shorter than the badges together (a 148 px overflow on the Crew tab).
  testWidgets('the first mate row lays out at the largest text size', (
    t,
  ) async {
    final errors = <String>[];
    final previous = FlutterError.onError;
    FlutterError.onError = (d) =>
        errors.add(d.exceptionAsString().split('\n').first);
    try {
      await withPhone(
        t,
        size: const Size(390, 844),
        scale: 3.0,
        body: () async {
          final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
          final entry = (
            crewmate: CrewmateEntry.fromJson({
              'id': 'a',
              'name': 'Ana',
              'state': 'idle',
              'agent': 'claude',
              'queued': 0,
              'first_mate': true,
              'status': 'paused',
              'last': {'ts': now - 300, 'text': 'hi'},
            }),
            device: const MacDevice(nodeId: 'n', name: 'n'),
            hostName: 'h',
            online: true,
          );
          await t.pumpWidget(
            appAround(
              Scaffold(
                body: CrewmateRow(
                  entry: entry,
                  showServer: false,
                  onTap: () {},
                ),
              ),
            ),
          );
          await settle(t, 300);
        },
      );
    } finally {
      FlutterError.onError = previous;
    }
    expect(errors, isEmpty);
  });

  // pt-BR "Configurações" is wider than a 390 pt phone at the largest text size: it shrinks to fit rather than break
  // inside the word ("Configuraçõe" / "s").
  testWidgets(
    'a title wider than the screen shrinks and keeps its word whole',
    (t) async {
      await withPhone(
        t,
        size: const Size(390, 844),
        scale: 3.1,
        body: () async {
          await t.pumpWidget(
            appAround(const Scaffold(body: TabTitle('Configurações'))),
          );
          expect(_roomForWord(t, 'Configurações'), greaterThanOrEqualTo(0));
          expect(
            t.getRect(find.text('Configurações')).right,
            lessThanOrEqualTo(390),
          );
        },
      );
    },
  );
}
