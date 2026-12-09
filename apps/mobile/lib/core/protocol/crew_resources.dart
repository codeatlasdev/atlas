/// CPU, disk and heavy-job limits of a crewmate (`crewmate_resources`, cap `crew_resources`, #710): what applies, where
/// each number comes from, what the server can apply at all, and what the crewmate has used.
library;

/// A limit and the setting it came from: `crewmate`, `group`, `server` or `built_in`.
class SourcedLimit {
  const SourcedLimit(this.value, this.source);
  final num value;
  final String source;

  static SourcedLimit? from(Object? j) {
    if (j is! Map || j['value'] is! num) return null;
    return SourcedLimit(
      j['value'] as num,
      j['source'] as String? ?? 'built_in',
    );
  }
}

/// Whether the server can apply one kind of limit, and hostd's sentence when it cannot.
class LimitControl {
  const LimitControl(this.available, this.reason);
  final bool available;
  final String? reason;

  factory LimitControl.from(Object? j) => j is Map
      ? LimitControl(j['available'] == true, j['reason'] as String?)
      : const LimitControl(false, null);
}

class CrewmateResources {
  const CrewmateResources({
    required this.cpu,
    required this.ioRead,
    required this.ioWrite,
    required this.heavyHold,
    required this.cpuControl,
    required this.ioControl,
    this.cpuUsedSeconds,
    this.throttledShare,
    this.memoryPeak,
    this.ioReadBytes,
    this.ioWriteBytes,
  });

  /// Percent of one core, bytes per second, minutes (`0` is no limit); `null` is no cap.
  final SourcedLimit? cpu;
  final SourcedLimit? ioRead;
  final SourcedLimit? ioWrite;
  final SourcedLimit heavyHold;
  final LimitControl cpuControl;
  final LimitControl ioControl;
  final double? cpuUsedSeconds;
  final double? throttledShare;
  final int? memoryPeak;
  final int? ioReadBytes;
  final int? ioWriteBytes;

  factory CrewmateResources.fromJson(Map<String, dynamic> j) {
    final l = (j['limits'] as Map?)?.cast<String, dynamic>() ?? const {};
    final a = (j['applies'] as Map?)?.cast<String, dynamic>() ?? const {};
    final now = (j['now'] as Map?)?.cast<String, dynamic>();
    int sum(String k) => [
      for (final d in (now?['io'] as List?) ?? const [])
        if (d is Map && d[k] is num) (d[k] as num).toInt(),
    ].fold(0, (x, y) => x + y);
    return CrewmateResources(
      cpu: SourcedLimit.from(l['cpu_max_pct']),
      ioRead: SourcedLimit.from(l['io_read_bps_max']),
      ioWrite: SourcedLimit.from(l['io_write_bps_max']),
      heavyHold:
          SourcedLimit.from(l['heavy_hold_minutes']) ??
          const SourcedLimit(60, 'built_in'),
      cpuControl: LimitControl.from(a['cpu']),
      ioControl: LimitControl.from(a['io']),
      cpuUsedSeconds: (now?['cpu_usage_s'] as num?)?.toDouble(),
      throttledShare: (now?['throttled_share'] as num?)?.toDouble(),
      memoryPeak: (now?['memory_peak'] as num?)?.toInt(),
      ioReadBytes: now == null ? null : sum('read_bytes'),
      ioWriteBytes: now == null ? null : sum('write_bytes'),
    );
  }
}

/// What a person typed in a CPU box (cores), as percent of one core hostd takes; empty is `0`, no cap. `null` for text
/// that is no number.
int? coresToPct(String text) {
  final t = text.trim().replaceAll(',', '.');
  if (t.isEmpty) return 0;
  final n = double.tryParse(t);
  return n == null || n < 0 ? null : (n * 100).round();
}

/// MB per second to bytes per second; empty is `0`, no cap; `null` for no number.
int? mbToBps(String text) {
  final t = text.trim().replaceAll(',', '.');
  if (t.isEmpty) return 0;
  final n = double.tryParse(t);
  return n == null || n < 0 ? null : (n * 1024 * 1024).round();
}

/// Minutes of a heavy job's hold: empty takes the setting off (`-1`), `0` is no limit; `null` for anything else.
int? holdFromText(String text) {
  final t = text.trim();
  if (t.isEmpty) return -1;
  final n = int.tryParse(t);
  return n == null || n < 0 || n > 1440 ? null : n;
}

/// Cores for a box from percent of one core, `''` for no setting.
String pctToCores(num? pct) =>
    pct == null ? '' : '${(pct / 100)}'.replaceFirst(RegExp(r'\.0$'), '');

/// MB per second for a box from bytes per second, `''` for no setting.
String bpsToMb(num? bps) => bps == null
    ? ''
    : '${(bps / 1048576 * 10).round() / 10}'.replaceFirst(RegExp(r'\.0$'), '');
