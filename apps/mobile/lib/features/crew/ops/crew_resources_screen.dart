/// A crewmate's CPU, disk and heavy-job limits and what it has used (`crewmate_resources`, #710). The phone may set
/// the crewmate's own limits (`Act` scope, as `crewmate_limits_set` is); a limit the server cannot apply (a Mac, a
/// Windows computer, a server without the helper) says so in words and has no box.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_resources.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart'
    show HostRefusal;
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_groups.dart' show callGroup;
import 'package:atlas_mobile/core/ui/problem.dart';

typedef _Key = ({MacDevice device, String crewmateId});

final crewResourcesProvider = FutureProvider.autoDispose
    .family<CrewmateResources, _Key>((ref, key) async {
      final mux = await requireMux(ref, key.device);
      final resp = await mux.call('crewmate_resources', {'id': key.crewmateId});
      if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
      return CrewmateResources.fromJson(
        (resp['data'] as Map).cast<String, dynamic>(),
      );
    });

class CrewResourcesScreen extends ConsumerStatefulWidget {
  const CrewResourcesScreen({
    super.key,
    required this.device,
    required this.crewmateId,
    required this.name,
  });
  final MacDevice device;
  final String crewmateId;
  final String name;

  @override
  ConsumerState<CrewResourcesScreen> createState() => _State();
}

class _State extends ConsumerState<CrewResourcesScreen> {
  final _cpu = TextEditingController();
  final _read = TextEditingController();
  final _write = TextEditingController();
  final _hold = TextEditingController();
  bool _filled = false;
  bool _saving = false;

  _Key get _key => (device: widget.device, crewmateId: widget.crewmateId);

  @override
  void dispose() {
    _cpu.dispose();
    _read.dispose();
    _write.dispose();
    _hold.dispose();
    super.dispose();
  }

  /// The boxes hold what this crewmate sets itself, not what it inherits.
  void _fill(CrewmateResources r) {
    if (_filled) return;
    _filled = true;
    num? own(SourcedLimit? s) => s?.source == 'crewmate' ? s!.value : null;
    _cpu.text = pctToCores(own(r.cpu));
    _read.text = bpsToMb(own(r.ioRead));
    _write.text = bpsToMb(own(r.ioWrite));
    _hold.text = r.heavyHold.source == 'crewmate' ? '${r.heavyHold.value}' : '';
  }

  String _source(String s) {
    final l = context.l10n;
    return switch (s) {
      'crewmate' => l.mobile_crew_resources_source_crewmate,
      'group' => l.mobile_crew_resources_source_group,
      'server' => l.mobile_crew_resources_source_server,
      _ => l.mobile_crew_resources_source_built_in,
    };
  }

  Future<void> _save(CrewmateResources r) async {
    final l = context.l10n;
    final cpu = coresToPct(_cpu.text);
    final read = mbToBps(_read.text);
    final write = mbToBps(_write.text);
    final hold = holdFromText(_hold.text);
    if (cpu == null || read == null || write == null || hold == null) {
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(SnackBar(content: Text(l.mobile_crew_resources_invalid)));
      return;
    }
    setState(() => _saving = true);
    try {
      await callGroup(ref, widget.device, 'crewmate_limits_set', {
        'id': widget.crewmateId,
        if (r.cpuControl.available) 'cpu_max_pct': cpu,
        if (r.ioControl.available) 'io_read_bps_max': read,
        if (r.ioControl.available) 'io_write_bps_max': write,
        'heavy_hold_minutes': hold,
      });
      _filled = false;
      ref.invalidate(crewResourcesProvider(_key));
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(problemLine(context.l10n, e))));
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final value = ref.watch(crewResourcesProvider(_key));
    return Scaffold(
      appBar: AppBar(title: Text(l.mobile_crew_resources_title)),
      body: AsyncView(
        value: value,
        errorTitle: l.mobile_crew_resources_error,
        onRetry: () => ref.invalidate(crewResourcesProvider(_key)),
        data: (r) {
          _fill(r);
          String cap(SourcedLimit? s, String Function(num) fmt) => s == null
              ? l.mobile_crew_resources_no_cap
              : l.mobile_crew_resources_from(fmt(s.value), _source(s.source));
          final slowed = r.throttledShare ?? 0;
          return ListView(
            padding: const EdgeInsets.fromLTRB(
              Space.lg,
              Space.sm,
              Space.lg,
              Space.xxl,
            ),
            children: [
              Text(
                l.mobile_crew_resources_intro(widget.name),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
              const SizedBox(height: Space.lg),
              _Line(
                l.mobile_crew_resources_cpu,
                r.cpuControl.available
                    ? cap(
                        r.cpu,
                        (v) => l.mobile_crew_resources_cores(pctToCores(v)),
                      )
                    : l.mobile_crew_resources_unavailable,
              ),
              _Line(
                l.mobile_crew_resources_io_read,
                r.ioControl.available
                    ? cap(
                        r.ioRead,
                        (v) => l.mobile_crew_resources_mb(bpsToMb(v)),
                      )
                    : l.mobile_crew_resources_unavailable,
              ),
              _Line(
                l.mobile_crew_resources_io_write,
                r.ioControl.available
                    ? cap(
                        r.ioWrite,
                        (v) => l.mobile_crew_resources_mb(bpsToMb(v)),
                      )
                    : l.mobile_crew_resources_unavailable,
              ),
              _Line(
                l.mobile_crew_resources_heavy,
                r.heavyHold.value == 0
                    ? l.mobile_crew_resources_no_limit
                    : l.mobile_crew_resources_minutes_from(
                        r.heavyHold.value.toInt(),
                        _source(r.heavyHold.source),
                      ),
              ),
              if (r.cpuUsedSeconds != null) ...[
                const SizedBox(height: Space.md),
                Text(
                  l.mobile_crew_resources_used(
                    r.cpuUsedSeconds!.round(),
                    context.l10n.mobile_crew_ops_crew_resources_screen_mb(
                      (r.memoryPeak ?? 0) ~/ 1048576,
                    ),
                    context.l10n.mobile_crew_ops_crew_resources_screen_mb(
                      (r.ioReadBytes ?? 0) ~/ 1048576,
                    ),
                    context.l10n.mobile_crew_ops_crew_resources_screen_mb(
                      (r.ioWriteBytes ?? 0) ~/ 1048576,
                    ),
                  ),
                  style: Theme.of(context).textTheme.bodySmall!
                      .copyWith(color: c.muted),
                ),
                if (slowed > 0)
                  Text(
                    l.mobile_crew_resources_slowed((slowed * 100).round()),
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.warning),
                  ),
              ],
              const SizedBox(height: Space.xl),
              Text(
                l.mobile_crew_resources_own,
                style: Theme.of(context).textTheme.titleSmall,
              ),
              Text(
                l.mobile_crew_resources_own_hint,
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: c.muted),
              ),
              const SizedBox(height: Space.md),
              if (r.cpuControl.available)
                _Box(_cpu, l.mobile_crew_resources_cpu_box),
              if (r.ioControl.available) ...[
                _Box(_read, l.mobile_crew_resources_read_box),
                _Box(_write, l.mobile_crew_resources_write_box),
              ],
              _Box(_hold, l.mobile_crew_resources_hold_box),
              const SizedBox(height: Space.md),
              FilledButton(
                onPressed: _saving ? null : () => _save(r),
                child: Text(l.common_action_save),
              ),
            ],
          );
        },
      ),
    );
  }
}

class _Line extends StatelessWidget {
  const _Line(this.label, this.value);
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: Space.xs),
    child: Row(
      children: [
        Expanded(child: Text(label)),
        Flexible(child: Text(value, textAlign: TextAlign.end)),
      ],
    ),
  );
}

class _Box extends StatelessWidget {
  const _Box(this.controller, this.label);
  final TextEditingController controller;
  final String label;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: Space.sm),
    child: TextField(
      controller: controller,
      keyboardType: const TextInputType.numberWithOptions(decimal: true),
      decoration: InputDecoration(labelText: label),
    ),
  );
}
