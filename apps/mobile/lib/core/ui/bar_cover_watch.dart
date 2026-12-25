import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

/// Whether something on one of the tabs' navigators needs the room the floating tab bar takes: a popup (bottom
/// sheet, dialog, menu) or a screen pushed over a tab.
///
/// The bar is drawn by the shell above the tabs' navigators, so anything opened inside a tab would be drawn under
/// it: its buttons hidden and the bar still tappable over them (the "Find your computer on Wi-Fi" sheet in
/// Settings, 2026-11-20; the Save button of Crew settings, 1.0.2). The shell hides the bar while [covered] is true,
/// so no screen, present or future, has to remember anything: every route of every tab is seen here. Only a tab's
/// own page (the router's, built from a [Page]) keeps the bar.
///
/// One [observer] per navigator (a [NavigatorObserver] can be attached to one navigator only); they share the set.
class BarCoverWatch {
  final _covering = <Route<dynamic>>{};
  final ValueNotifier<bool> _any = ValueNotifier(false);

  /// True while a popup or a pushed screen is on a tab's navigator.
  ValueListenable<bool> get covered => _any;

  /// A new observer for one navigator.
  NavigatorObserver observer() => _CoverObserver(this);

  void _add(Route<dynamic>? r) {
    if (r != null && (r is PopupRoute || r.settings is! Page)) _covering.add(r);
    _any.value = _covering.isNotEmpty;
  }

  void _remove(Route<dynamic>? r) {
    if (r != null) _covering.remove(r);
    _any.value = _covering.isNotEmpty;
  }

  void dispose() => _any.dispose();
}

class _CoverObserver extends NavigatorObserver {
  _CoverObserver(this.watch);
  final BarCoverWatch watch;

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      watch._add(route);

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      watch._remove(route);

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      watch._remove(route);

  @override
  void didReplace({Route<dynamic>? newRoute, Route<dynamic>? oldRoute}) {
    watch._remove(oldRoute);
    watch._add(newRoute);
  }
}
