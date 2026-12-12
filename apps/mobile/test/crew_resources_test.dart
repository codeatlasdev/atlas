import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'package:atlas_mobile/core/protocol/crew_resources.dart';

// CPU, disk and heavy-job limits (#710). The payload is what the Rust serializer wrote (`crew_resources.json`, from a
// real hostd: crates/atlas-host/src/crew/tests/resource_limits.rs).
Map<String, dynamic> _fixture() => (jsonDecode(
  File('../../testdata/crew/crew_resources.json').readAsStringSync(),
) as Map).cast<String, dynamic>();

void main() {
  test('a crewmate reads as hostd serialized it: sources, caps and what the server can apply', () {
    final r = CrewmateResources.fromJson(
      (_fixture()['crewmate_resources'] as Map).cast<String, dynamic>(),
    );
    expect(r.cpu?.value, 200);
    expect(r.cpu?.source, 'crewmate');
    expect(r.ioRead?.value, 8 * 1024 * 1024);
    // The server's hold applies where the crewmate said nothing; its write cap, nothing set anywhere.
    expect(r.heavyHold.value, 30);
    expect(r.heavyHold.source, 'server');
    expect(r.ioWrite, isNull);
    // This hostd has no spawn helper: CPU and disk are not available, and it says so.
    expect(r.cpuControl.available, isFalse);
    expect(r.ioControl.available, isFalse);
    // No leaf, no counters.
    expect(r.cpuUsedSeconds, isNull);
  });

  test('the counters of a leaf are summed over its disks', () {
    final r = CrewmateResources.fromJson({
      'limits': {
        'heavy_hold_minutes': {'value': 60, 'source': 'built_in'},
      },
      'applies': {
        'cpu': {'available': true},
        'io': {'available': true, 'device': '8:0'},
      },
      'now': {
        'cpu_usage_s': 12.5,
        'throttled_share': 0.25,
        'memory_peak': 1048576,
        'io': [
          {'dev': '8:0', 'read_bytes': 100, 'write_bytes': 7},
          {'dev': '259:0', 'read_bytes': 5, 'write_bytes': 3},
        ],
      },
    });
    expect(r.cpuControl.available, isTrue);
    expect((r.cpuUsedSeconds, r.throttledShare), (12.5, 0.25));
    expect((r.ioReadBytes, r.ioWriteBytes), (105, 10));
  });

  test('what a person types becomes what hostd takes', () {
    expect(coresToPct('2'), 200);
    expect(coresToPct('1,5'), 150);
    expect(coresToPct(''), 0);
    expect(coresToPct('many'), isNull);
    expect(coresToPct('-1'), isNull);
    expect(mbToBps('50'), 50 * 1024 * 1024);
    expect(mbToBps(''), 0);
    expect(mbToBps('fast'), isNull);
    expect(holdFromText('45'), 45);
    expect(holdFromText('0'), 0);
    expect(holdFromText(''), -1);
    expect(holdFromText('1441'), isNull);
    expect(pctToCores(250), '2.5');
    expect(pctToCores(200), '2');
    expect(pctToCores(null), '');
    expect(bpsToMb(50 * 1024 * 1024), '50');
  });
}
