import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/features/crew/command_id.dart';

// #682: hostd answers a repeat of a mutating crew command with the first result, so what matters on the phone is
// which id each attempt of an action carries.
void main() {
  Future<Map<String, dynamic>> reply(bool ok) async => {'ok': ok};

  test(
    'a failed attempt keeps its id for the retry; a success retires it',
    () async {
      final seen = <String>[];
      Future<Map<String, dynamic>> send(String id, bool ok) {
        seen.add(id);
        return reply(ok);
      }

      await withCommandId('task:c:fix it', (id) => send(id, false));
      await withCommandId('task:c:fix it', (id) => send(id, false));
      await withCommandId('task:c:fix it', (id) => send(id, true));
      // The same words sent after it went through are a new task.
      await withCommandId('task:c:fix it', (id) => send(id, true));

      expect(seen[1], seen[0]);
      expect(seen[2], seen[0]);
      expect(seen[3], isNot(seen[0]));
    },
  );

  test(
    'two actions never share an id, and an id is a printable token',
    () async {
      final seen = <String>[];
      await withCommandId('a', (id) async {
        seen.add(id);
        return {'ok': false};
      });
      await withCommandId('b', (id) async {
        seen.add(id);
        return {'ok': false};
      });
      expect(seen[0], isNot(seen[1]));
      for (final id in seen) {
        expect(id, matches(RegExp(r'^[0-9a-f]{32}$')));
      }
    },
  );
}
