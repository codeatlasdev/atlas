// The room a crewmate's chat keeps for what floats over the end of the thread (#1391): with a task running, the newest
// message and its "Working" line must end above the working row, and the working row above the composer's "Read-only"
// switch, at the default text size and at the largest. Real chat screen, real providers, a scripted crew server.
import 'dart:typed_data';

import 'package:flutter/rendering.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/voice/platform_speech.dart';
import 'package:atlas_mobile/core/voice/read_aloud.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_chat_screen.dart';
import 'package:atlas_mobile/features/crew/chat/working_row.dart';

import 'support/demo_harness.dart';
import 'support/fake_speech.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');
const _id = 'crewmate-1';
final _screen = GlobalKey();

/// The chat of the demo computer's working crewmate on an iPhone-sized screen at [scale] and [locale].
Future<void> _open(
  WidgetTester t, {
  required double scale,
  Locale locale = const Locale('en'),
}) async {
  final view = t.view;
  view.physicalSize = const Size(393, 852);
  view.devicePixelRatio = 1;
  view.padding = const FakeViewPadding(top: 47, bottom: 34);
  view.viewPadding = const FakeViewPadding(top: 47, bottom: 34);
  t.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(() {
    view.resetPhysicalSize();
    view.resetDevicePixelRatio();
    view.resetPadding();
    view.resetViewPadding();
    t.platformDispatcher.clearAllTestValues();
  });
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage(const [_mac])),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => demoTransport(),
        ),
        readAloudStoreProvider.overrideWithValue(MemoryReadAloudStore()),
        speechSynthesizerProvider.overrideWithValue(FakeSpeech()),
      ],
      child: RepaintBoundary(
        key: _screen,
        child: MaterialApp(
          theme: atlasTheme(),
          locale: locale,
          localizationsDelegates: atlasLocalizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          home: const CrewmateChatScreen(device: _mac, crewmateId: _id),
        ),
      ),
    ),
  );
  await settle(t);
}

/// The newest exchange ends above the working row, and the working row above the composer's read-only switch.
void _expectClear(WidgetTester t, String when) {
  final working = find.byType(CrewmateWorkingRow);
  final readOnly = find.byKey(const ValueKey('read-only-switch'));
  expect(working, findsOneWidget);
  expect(readOnly, findsOneWidget);
  // The "Working" line of the newest task is the last thing of the thread: its own box, not a guess from the prompt's.
  final line = find.ancestor(
    of: find.textContaining(RegExp('Working|Trabalhando')).first,
    matching: find.byType(Row),
  );
  final lineBottom = t.getRect(line.first).bottom;
  final rowTop = t.getRect(working).top;
  final rowBottom = t.getRect(working).bottom;
  final switchTop = t.getRect(readOnly).top;
  expect(
    lineBottom,
    lessThanOrEqualTo(rowTop + .5),
    reason:
        '$when: the task\'s working line ends at $lineBottom, under the working row that starts at $rowTop',
  );
  expect(
    rowBottom,
    lessThanOrEqualTo(switchTop + .5),
    reason:
        '$when: the working row ends at $rowBottom, under the read-only switch that starts at $switchTop',
  );
}

/// The screen's pixels now (device pixel ratio 1: one pixel per logical pixel).
Future<ByteData> _pixels(WidgetTester t) async {
  final boundary = t.renderObject<RenderRepaintBoundary>(find.byKey(_screen));
  return (await t.runAsync(() async {
    final image = await boundary.toImage();
    final data = await image.toByteData();
    image.dispose();
    return data;
  }))!;
}

Color _at(ByteData d, int width, int x, int y) {
  final o = (y * width + x) * 4;
  return Color.fromARGB(
    d.getUint8(o + 3),
    d.getUint8(o),
    d.getUint8(o + 1),
    d.getUint8(o + 2),
  );
}

/// With the reader anywhere in the thread (a message can always be scrolled under the floating composer), what sits
/// behind the working row and the read-only switch is the app's ground: no bubble shows through between their words.
Future<void> _expectNothingShowsThrough(WidgetTester t, String when) async {
  final list = t.widget<ListView>(
    find.byWidgetPredicate((w) => w is ListView && w.reverse),
  );
  final position = list.controller!.position;
  final ground = AtlasColors.of(t.element(find.byType(CrewmateWorkingRow)))
      .ground;
  final working = t.getRect(find.byType(CrewmateWorkingRow));
  final chip = t.getRect(find.byKey(const ValueKey('read-only-switch')));
  const width = 393;
  final offsets = [
    for (
      var o = 0.0;
      o < position.maxScrollExtent;
      o += position.maxScrollExtent / 24
    )
      o,
    position.maxScrollExtent,
  ];
  for (final offset in offsets) {
    position.jumpTo(offset);
    await t.pump();
    final d = await _pixels(t);
    // The bottom padding of the working row is empty across the whole row; so is the read-only row to the right of its chip.
    final probes = <(String, int, int)>[
      for (var x = 16; x < width - 16; x += 8)
        ('working row', x, (working.bottom - 2).round()),
      for (var x = (chip.right + 16).round(); x < width - 16; x += 8)
        ('read-only row', x, chip.center.dy.round()),
    ];
    for (final (what, x, y) in probes) {
      expect(
        _at(d, width, x, y),
        ground,
        reason:
            '$when: at scroll offset ${offset.round()} a message shows through behind the $what at ($x, $y)',
      );
    }
  }
}

void main() {
  for (final (name, scale, locale) in [
    ('default text, English', 1.0, const Locale('en')),
    ('default text, pt-BR', 1.0, const Locale('pt', 'BR')),
    ('the largest text, English', 3.0, const Locale('en')),
    ('the largest text, pt-BR', 3.0, const Locale('pt', 'BR')),
  ]) {
    testWidgets('a running task: the newest message clears the working row, '
        'and the working row clears the read-only switch ($name)', (t) async {
      await _open(t, scale: scale, locale: locale);
      _expectClear(t, name);
    });
  }

  testWidgets('the text size changes while the chat is open: the room follows '
      'on every frame it settles on', (t) async {
    await _open(t, scale: 1);
    _expectClear(t, 'default');
    for (final scale in [3.0, 1.0, 2.0]) {
      t.platformDispatcher.textScaleFactorTestValue = scale;
      await settle(t);
      _expectClear(t, 'after the text went to ${scale}x');
    }
  });

  for (final scale in [1.0, 3.0]) {
    testWidgets('a message scrolled under the composer does not show through '
        'behind the working row or the read-only switch (${scale}x text)', (
      t,
    ) async {
      await _open(t, scale: scale);
      await _expectNothingShowsThrough(t, '${scale}x text');
    });
  }
}
