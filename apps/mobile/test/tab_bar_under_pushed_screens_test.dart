import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/transport/transport.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/bottom_bar.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/main.dart';

import 'support/demo_harness.dart';
import 'support/fake_permissions.dart';

// Regression (1.0.2): Crew settings, opened from the Crew tab, ended with its Save button under the floating tab bar:
// it could not be tapped. A screen pushed inside a tab is drawn under the bar the shell paints, so the bar has to be
// gone while one is open, for every such screen and not one padding per screen.

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// The demo computer with long lists where the demo answers with few or none.
class _LongLists implements Transport {
  final _inner = demoTransport();
  final _out = StreamController<String>.broadcast();
  late final StreamSubscription<String> _sub = _inner.incomingLines.listen(
    (l) => _out.add(_lengthen(l)),
  );

  static Object? _fixture(String name) =>
      jsonDecode(File('../../testdata/crew/$name').readAsStringSync());

  /// Repeats every list of records in a reply, each copy with its own ids.
  static Object? _grow(Object? v) {
    if (v is Map<String, dynamic>) {
      return v.map((k, x) => MapEntry(k, _grow(x)));
    }
    if (v is! List) return v;
    // Only rows that are told apart by an id or a sequence: two engines with one name would be one key twice.
    final rows =
        v.isNotEmpty &&
        v.every((r) => r is Map && (r['id'] is String || r['seq'] is int));
    if (!rows) return v.map(_grow).toList();
    return [
      for (var copy = 0; copy < 15; copy++)
        for (final row in v.cast<Map<String, dynamic>>())
          {
            ...?(_grow(row) as Map<String, dynamic>?),
            if (copy > 0 && row['id'] is String) 'id': '${row['id']}-$copy',
            if (copy > 0 && row['seq'] is int) 'seq': row['seq'] + 1000 * copy,
          },
    ];
  }

  final _canned = <Object, Object?>{};

  String _lengthen(String line) {
    final j = jsonDecode(line) as Map<String, dynamic>;
    final canned = _canned.remove(j['id']);
    if (canned != null) {
      j['ok'] = true;
      j['data'] = canned;
      j.remove('error');
    }
    if (j['data'] != null) j['data'] = _grow(j['data']);
    return jsonEncode(j);
  }

  @override
  Stream<String> get incomingLines {
    _sub;
    return _out.stream;
  }

  @override
  Future<void> sendLine(String line) {
    final j = jsonDecode(line) as Map<String, dynamic>;
    final canned = switch (j['cmd']) {
      'knowledge_list' => _fixture('knowledge_list.json'),
      'crew_digest_list' => _fixture('crew_digest_list.json'),
      'member_list' => (_fixture('member_list_people.json') as Map)['as_owner'],
      _ => null,
    };
    if (canned != null) _canned[j['id'] as Object] = canned;
    return _inner.sendLine(line);
  }

  @override
  Future<void> close() async {
    await _inner.close();
    await _out.close();
  }
}

Finder get _bar => find.byType(AtlasBottomBar);

Future<void> _launch(WidgetTester t) async {
  await t.binding.setSurfaceSize(const Size(393, 852));
  addTearDown(() => t.binding.setSurfaceSize(null));
  final router = buildRouter();
  addTearDown(router.dispose);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(DemoStorage([_mac])),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => _LongLists(),
        ),
        onboardingSeenProvider.overrideWith((_) => true),
        permissionsProvider.overrideWithValue(FakePermissions()),
      ],
      child: MaterialApp.router(theme: atlasTheme(), routerConfig: router),
    ),
  );
  await settle(t);
}

Future<void> _openCrew(WidgetTester t) async {
  await t.tap(find.byType(SettingsButton));
  await settle(t);
  await t.scrollUntilVisible(
    find.text('Atlas Crew'),
    200,
    scrollable: find.byType(Scrollable).hitTestable().first,
  );
  await t.tap(find.text('Atlas Crew'));
  await settle(t);
  // The demo computer offers a crew server once; not part of this.
  final later = find.text('Not now');
  if (later.evaluate().isNotEmpty) {
    await t.tap(later.last);
    await settle(t);
  }
}

Finder get _menuItems => find.byType(PopupMenuItem<String>);

Future<void> _openMenu(WidgetTester t) async {
  t
      .state<PopupMenuButtonState<String>>(
        find
            .descendant(
              of: find.byKey(const Key('crew-ops-menu')),
              matching: find.byType(PopupMenuButton<String>),
              matchRoot: true,
            )
            .first,
      )
      .showButtonMenu();
  await settle(t);
}

/// Scrolls the screen on top to its end and checks that nothing of the bar is in the way of its lowest control.
Future<void> _lastControlIsReachable(WidgetTester t, String screen) async {
  final vertical = find.byWidgetPredicate(
    (w) => w is Scrollable && w.axis == Axis.vertical,
  );
  for (var i = 0; i < 6; i++) {
    final shown = vertical.hitTestable().evaluate();
    if (shown.isEmpty) break;
    final position =
        ((shown.last as StatefulElement).state as ScrollableState).position;
    position.jumpTo(position.maxScrollExtent);
    await settle(t);
  }
  expect(_bar.hitTestable(), findsNothing, reason: '$screen: the bar is on it');

  final route = ModalRoute.of(t.element(find.byType(Scaffold).last))!;
  Element? lowest;
  var bottom = 0.0;
  for (final e
      in find
          .byWidgetPredicate(
            (w) => w is ButtonStyleButton || w is InkWell || w is Switch,
          )
          .evaluate()) {
    if (ModalRoute.of(e) != route) continue;
    final box = e.renderObject! as RenderBox;
    final r = box.localToGlobal(Offset.zero) & box.size;
    if (r.bottom > bottom && r.center.dy < 852 && r.center.dy > 0) {
      bottom = r.bottom;
      lowest = e;
    }
  }
  expect(lowest, isNotNull, reason: '$screen has no control at all');
  expect(
    find.byElementPredicate((e) => e == lowest).hitTestable(),
    findsOneWidget,
    reason: '$screen: ${lowest!.widget} is covered',
  );
}

void main() {
  testWidgets('every screen of the crew menu ends clear of the tab bar', (
    t,
  ) async {
    await _launch(t);
    await _openCrew(t);
    await _openMenu(t);
    final count = _menuItems.evaluate().length;
    expect(count, greaterThanOrEqualTo(6));
    await t.tapAt(const Offset(5, 400));
    await settle(t);

    for (var i = 0; i < count; i++) {
      await _openMenu(t);
      final item = _menuItems.at(i);
      final name = (t.widget<PopupMenuItem<String>>(item).child! as Text).data!;
      await t.tap(item);
      await settle(t);
      await _lastControlIsReachable(t, name);
      await t.pageBack();
      await settle(t);
      expect(_bar.hitTestable(), findsNothing, reason: 'back from $name');
    }
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 30));
  });

  testWidgets('a screen pushed from a pushed crew screen is clear too', (
    t,
  ) async {
    await _launch(t);
    await _openCrew(t);
    await _openMenu(t);
    await t.tap(
      find.descendant(of: _menuItems, matching: find.text('Crew settings')),
    );
    await settle(t);
    await _lastControlIsReachable(t, 'Crew settings');
    // Back up to the first row, which opens the next screen.
    await t.scrollUntilVisible(
      find.byKey(const Key('crew-settings-people')),
      -300,
      scrollable: find
          .descendant(
            of: find.byType(ListView).hitTestable().last,
            matching: find.byType(Scrollable),
          )
          .first,
    );
    await settle(t);
    await t.tap(find.byKey(const Key('crew-settings-people')));
    await settle(t);
    await _lastControlIsReachable(t, 'People from Crew settings');
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 30));
  });

  testWidgets('any new screen a tab pushes hides the bar without asking', (
    t,
  ) async {
    await _launch(t);
    await t.tap(find.byIcon(Icons.folder_outlined));
    await settle(t);
    final home = t.element(find.byType(HomeScreen));
    unawaited(
      Navigator.of(home).push(
        MaterialPageRoute<void>(
          builder: (_) => const Scaffold(body: Text('a new screen')),
        ),
      ),
    );
    await settle(t);
    expect(_bar.hitTestable(), findsNothing);
    Navigator.of(t.element(find.text('a new screen'))).pop();
    await settle(t);
    expect(_bar.hitTestable(), findsOneWidget);
    await t.pumpWidget(const SizedBox());
    await t.pump(const Duration(seconds: 30));
  });
}
