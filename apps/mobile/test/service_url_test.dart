import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/features/projects/detail/service_card.dart';
import 'package:atlas_mobile/features/projects/project_metrics.dart';

const _url = 'http://web.shop--coral.localhost:7980';

void main() {
  test('ServiceInfo reads url and hostname; both are null when absent', () {
    final named = ServiceInfo.fromJson({
      'name': 'web',
      'state': 'running',
      'port': 7980,
      'hostname': 'web.shop--coral.localhost',
      'url': _url,
    });
    expect((named.url, named.hostname), (_url, 'web.shop--coral.localhost'));
    final bare = ServiceInfo.fromJson({'name': 'db', 'state': 'stopped'});
    expect((bare.url, bare.hostname), (null, null));
  });

  test(
    'ProjectSnapshot takes the service url from the live status, else config',
    () {
      ProjectSnapshot parse(Map<String, dynamic> status) =>
          ProjectSnapshot.fromDetail({
            'config': {
              'services': [
                {
                  'name': 'web',
                  'port': 7980,
                  'url': 'http://web.shop.localhost:7980',
                },
                {'name': 'db', 'port': null, 'url': null},
              ],
            },
            'status': status,
          });
      final stopped = parse({});
      expect(stopped.services[0].url, 'http://web.shop.localhost:7980');
      expect(stopped.services[1].url, isNull);
      final live = parse({
        'running': true,
        'services': [
          {'name': 'web', 'state': 'running', 'url': _url},
        ],
      });
      expect(live.services[0].url, _url);
    },
  );

  testWidgets('a service with a named URL shows it and copies it', (t) async {
    String? copied;
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = (call.arguments as Map)['text'] as String;
        }
        return null;
      },
    );
    addTearDown(
      () => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    const web = ServiceRow(
      name: 'web',
      state: 'running',
      port: 7980,
      url: _url,
    );
    const db = ServiceRow(name: 'db', state: 'running', port: 5432);
    await t.pumpWidget(
      MaterialApp(
        theme: atlasTheme(),
        home: Scaffold(
          body: Column(
            children: [
              for (final s in const [web, db])
                ServiceCard(
                  svc: s,
                  mem: const [],
                  color: Colors.blue,
                  busy: false,
                  onOp: (_) {},
                  onLogs: () {},
                ),
            ],
          ),
        ),
      ),
    );

    // The tile of a service without a URL keeps its port.
    expect(find.text('running · :5432'), findsOneWidget);

    await t.tap(find.text('web'));
    await t.pumpAndSettle();
    expect(find.text(_url), findsOneWidget);
    await t.tap(find.byKey(const ValueKey('service-url-copy')));
    await t.pump();
    expect(copied, _url);
    expect(find.text('URL copied'), findsOneWidget);
  });
}
