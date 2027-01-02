import 'package:flutter/foundation.dart';

/// The day and time the screens of a chat and the demo computer read. A test that compares pictures fixes it
/// ([fixWallClock] in `test/support`): a picture with "Today, January 1" in it is wrong the next day.
DateTime wallClock() => debugWallClock?.call() ?? DateTime.now();

@visibleForTesting
DateTime Function()? debugWallClock;
