/// The reads behind the digests screen (`crew_value`, `crew_digest_list`). A phone only reads: the digest is set up
/// at the computer. A crew server that does not report the capability is not asked.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_digest.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';

/// Whether [device] answers `crew_value` (`info.caps`).
final hasDigestsProvider = FutureProvider.autoDispose.family<bool, MacDevice>((
  ref,
  device,
) async {
  final info = await ref.watch(hostInfoProvider(device).future);
  return info.caps.contains(valueCap);
});

/// The digests [device] made, newest first.
final digestsProvider = FutureProvider.autoDispose
    .family<List<DigestMade>, MacDevice>((ref, device) async {
      final data = await callCrew(ref, device, 'crew_digest_list', {
        'limit': 10,
      });
      return parseDigests(data);
    });

/// What [span] of the crew did, now: the report a digest would carry.
typedef ReportKey = ({MacDevice device, Duration span});

final reportProvider = FutureProvider.autoDispose
    .family<ValueReport, ReportKey>((ref, key) async {
      final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
      final data = await callCrew(ref, key.device, 'crew_value', {
        'since': now - key.span.inSeconds,
        'until': now,
      });
      return ValueReport(data);
    });
