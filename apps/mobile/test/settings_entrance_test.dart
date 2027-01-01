// Settings does not move what is on screen when something arrives late: the paired computers, the
// notifications' status.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';
import 'package:atlas_mobile/core/demo/demo_computer.dart';
import 'package:atlas_mobile/core/permissions/permissions.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/push/push_provider.dart';
import 'package:atlas_mobile/core/storage/mac_storage.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/settings/settings_screen.dart';
import 'package:atlas_mobile/features/agents/roster/agents_screen.dart';
import 'package:atlas_mobile/features/home/home_screen.dart';
import 'package:atlas_mobile/main.dart';

import 'support/demo_harness.dart';
import 'support/frame_probe.dart';
import 'support/fake_permissions.dart';

const _mac = MacDevice(nodeId: 'mac-1', name: 'Mac');

/// Paired devices that load when the test says so (the first frames after launch, before storage answered).
class _GatedStorage extends DemoStorage {
  _GatedStorage(super.devices, this.gate);
  final Future<void> gate;
  @override
  Future<List<MacDevice>> loadDevices() async {
    await gate;
    return devices;
  }
}

/// The app's real routes and shell on a phone-sized screen. [reduced]: Reduce motion is on. [storage]: the paired
/// computers' storage (default: one computer, answered at once).
Future<void> _launch(
  WidgetTester t, {
  bool reduced = false,
  double height = 852,
  MacStorage? storage,
  List<Override> overrides = const [],
}) async {
  await t.binding.setSurfaceSize(Size(393, height));
  final router = buildRouter();
  addTearDown(router.dispose);
  await t.pumpWidget(
    ProviderScope(
      overrides: [
        macStorageProvider.overrideWithValue(storage ?? DemoStorage([_mac])),
        transportFactoryProvider.overrideWithValue(
          (_, _) async => demoTransport(),
        ),
        // Debug builds show the onboarding on every launch; a release build opens the dashboard.
        onboardingSeenProvider.overrideWith((_) => true),
        ...overrides,
      ],
      child: MaterialApp.router(
        theme: atlasTheme(),
        routerConfig: router,
        builder: (context, child) => MediaQuery(
          data: MediaQuery.of(context).copyWith(disableAnimations: reduced),
          child: child!,
        ),
      ),
    ),
  );
}

/// Opens Settings as the drawer does. [frames]: only let its entrance finish, without waiting for what loads.
Future<void> _openSettings(WidgetTester t, {bool frames = false}) async {
  unawaited(
    GoRouter.of(t.element(find.byType(AgentsScreen, skipOffstage: false)))
        .push<void>('/settings'),
  );
  if (!frames) return settle(t);
  await t.pump();
  await t.pump(const Duration(milliseconds: 600));
}

void main() {
  group('Settings opens without anything moving', () {
    // What arrives late must not move what is on screen; the page's own entrance is over by then.
    final parts = {
      'title': find.descendant(
        of: find.byType(SettingsScreen),
        matching: find.text('Settings'),
      ),
      'computers': find.descendant(
        of: find.byType(SettingsScreen),
        matching: find.text('Computers'),
      ),
      // The paired computer's row (its name).
      'card': find.descendant(
        of: find.byType(SettingsScreen),
        matching: find.text('Mac'),
      ),
      'pair': find.text('Pair another computer'),
      'privacy': find.text('Privacy policy'),
    };

    void noShift(FrameProbe p) {
      for (final name in parts.keys) {
        p.expectNoShift(name);
      }
    }

    testWidgets(
      'the very first thing after launch, before the paired computers have loaded',
      (t) async {
        final gate = Completer<void>();
        await _launch(t, storage: _GatedStorage([_mac], gate.future));
        await t.pump();

        await _openSettings(t, frames: true);
        final probe = FrameProbe(t, parts);
        await probe.record(const Duration(milliseconds: 100));
        gate.complete(); // storage answers while Settings is on screen
        await probe.record(const Duration(milliseconds: 600));
        noShift(probe);
      },
    );

    testWidgets('while the notifications status arrives', (t) async {
      final status = Completer<String?>();
      await _launch(
        t,
        overrides: [
          pushRegistrationProvider.overrideWith((_) => status.future),
          // Only notifications exist on this phone, and the row arrives with the answer.
          permissionsProvider.overrideWithValue(
            FakePermissions(
              states: {
                AtlasPermission.camera: PermissionState.unavailable,
                AtlasPermission.localNetwork: PermissionState.unavailable,
              },
            ),
          ),
          permissionStateProvider(AtlasPermission.notifications).overrideWith(
            (ref) => status.future.then((_) => PermissionState.granted),
          ),
        ],
      );
      await settle(t);
      await _openSettings(t);

      final probe = FrameProbe(t, {
        ...parts,
        'notifications': find.text('Notifications'),
      });
      await probe.record(const Duration(milliseconds: 100));
      status.complete('Notifications are on');
      await probe.record(const Duration(milliseconds: 600));
      // Nothing the user reads above the new row moves; what is below it slides open, never jumps a whole row.
      for (final name in ['title', 'computers', 'card', 'pair']) {
        probe.expectNoShift(name);
      }
      final tops = [
        for (final f in probe.frames)
          if (f['privacy']!.rect != null) f['privacy']!.rect!.top,
      ];
      final steps = [
        for (var k = 1; k < tops.length; k++) tops[k] - tops[k - 1],
      ];
      expect(
        steps.reduce((a, b) => a > b ? a : b),
        lessThan(40),
        reason: 'Privacy policy jumped by a whole row in one frame: $steps',
      );
      expect(
        tops.last - tops.first,
        greaterThan(40),
        reason: 'the Notifications row never opened',
      );
    });
  });
}
