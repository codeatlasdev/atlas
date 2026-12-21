import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/invite_link.dart';

// The link hostd writes (`invites::links`, pinned by crates/atlas-host/src/mobile/invite_tests.rs): the app's scheme and
// the join page with the same query behind its `#`.
const query =
    'node=ab12&name=box+one&addr=10.0.0.2%3A5000&addr=%5B%3A%3A1%5D%3A5001&relay=https%3A%2F%2Fr.example%2F&invite=ABCDEFGHJKMNPQRS&v=1';

void main() {
  test('the app link and the join page read the same', () {
    final app = InviteLink.parse('atlas://crew/join?$query');
    final web = InviteLink.parse(
      '  https://atlas.codeatlas.com.br/join#$query\n',
    );
    for (final l in [app, web]) {
      expect(l.nodeId, 'ab12');
      expect(l.token, 'ABCDEFGHJKMNPQRS');
      expect(l.name, 'box one');
      expect(l.addrs, ['10.0.0.2:5000', '[::1]:5001']);
      expect(l.relay, 'https://r.example/');
      expect(l.needsNewerApp, isFalse);
    }
    expect(app.device('Ship').name, 'Ship');
    expect(app.device().name, 'box one');
  });

  test('the link is found inside the message it was shared in', () {
    const web = 'https://atlas.codeatlas.com.br/join#$query';
    final message =
        'Ana invites you to Ship on Atlas as operator.\n\nJoin: $web\n\n'
        "Don't have Atlas yet? Install it first: https://atlas.codeatlas.com.br/download/\n\nThe invite works once.";
    expect(InviteLink.find(message), web);
    expect(
      InviteLink.find('Join: atlas://crew/join?$query, thanks'),
      'atlas://crew/join?$query',
    );
    expect(
      InviteLink.find('Install it: https://atlas.codeatlas.com.br/download/'),
      isNull,
    );
    expect(InviteLink.find('atlas-mobile://pair?node=n1&code=123456'), isNull);
    expect(
      InviteLink.parse(InviteLink.find(message)!).token,
      'ABCDEFGHJKMNPQRS',
    );
  });

  test('a link from a newer app says so instead of being misread', () {
    final l = InviteLink.parse('atlas://crew/join?node=ab&invite=X&v=9');
    expect(l.needsNewerApp, isTrue);
  });

  test('what is not an invite link is told from one, and a missing part says which', () {
    expect(InviteLink.looksLike('atlas://crew/join?$query'), isTrue);
    expect(InviteLink.looksLike('ATLAS://crew/join'), isTrue);
    expect(
      InviteLink.looksLike('https://x.example/join#invite=A&node=b'),
      isTrue,
    );
    for (final no in [
      'atlas-mobile://pair?node=ab&code=012345',
      'atlas://crew/joint?x=1',
      'https://example.com/join',
      '012345',
    ]) {
      expect(InviteLink.looksLike(no), isFalse, reason: no);
    }
    expect(
      () => InviteLink.parse('atlas://crew/join?invite=X'),
      throwsA(
        isA<FormatException>().having(
          (e) => e.message,
          'message',
          contains('server id'),
        ),
      ),
    );
    expect(
      () => InviteLink.parse('atlas://crew/join?node=ab'),
      throwsA(
        isA<FormatException>().having(
          (e) => e.message,
          'message',
          contains('invite'),
        ),
      ),
    );
  });
}
