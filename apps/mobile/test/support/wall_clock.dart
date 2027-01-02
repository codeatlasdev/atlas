import 'package:atlas_mobile/core/wall_clock.dart';
import 'package:flutter_test/flutter_test.dart';

/// Every test of this file happens on January 1, 2027, at noon: the day in the recorded pictures.
void fixWallClock() {
  setUp(() => debugWallClock = () => DateTime(2027, 1, 1, 12));
  tearDown(() => debugWallClock = null);
}
