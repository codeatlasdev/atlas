import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';

import 'support/per_platform_goldens.dart';

/// Dates come from `intl` in the app's language; the app's Material delegates load that data, a bare test tree has none.
/// Every golden is compared against the recording of the OS the test runs on (`support/per_platform_goldens.dart`).
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  await initializeDateFormatting();
  goldenFileComparator = PerPlatformGoldens(goldenFileComparator);
  await testMain();
}
