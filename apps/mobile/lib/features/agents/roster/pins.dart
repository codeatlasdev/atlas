import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/connection_notifier.dart';

/// The agents kept as big faces on top of the list, each as `node id/row id`. This phone only.
final pinsProvider = NotifierProvider<Pins, Set<String>>(Pins.new);

class Pins extends Notifier<Set<String>> {
  @override
  Set<String> build() {
    ref
        .read(macStorageProvider)
        .loadPins()
        .then((v) {
          if (ref.mounted) state = {...v, ...state};
        })
        .catchError(
          (Object _) {},
        ); // no platform storage: nothing was ever pinned
    return const {};
  }

  void toggle(String key) {
    state = state.contains(key) ? ({...state}..remove(key)) : {...state, key};
    ref.read(macStorageProvider).savePins(state).catchError((Object _) {});
  }
}
