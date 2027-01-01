import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:path_provider_platform_interface/path_provider_platform_interface.dart';

import 'support/per_platform_goldens.dart';

/// Dates come from `intl` in the app's language; the app's Material delegates load that data, a bare test tree has none.
/// Every golden is compared against the recording of the OS the test runs on (`support/per_platform_goldens.dart`).
/// A widget test's fake clock never gets a platform's answer: the app has no folder of its own here, so the
/// outbox keeps what it holds in memory. A test of the outbox's disk gives it a folder.
class _NoFolders extends PathProviderPlatform {
  @override
  Future<String?> getApplicationSupportPath() async => null;
}

Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  await initializeDateFormatting();
  PathProviderPlatform.instance = _NoFolders();
  goldenFileComparator = PerPlatformGoldens(goldenFileComparator);
  await testMain();
}
