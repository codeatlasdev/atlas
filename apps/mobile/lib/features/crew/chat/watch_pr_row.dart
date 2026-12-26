/// The switch on a finished task's review (#1247): while it is on, a failed check or a review comment on this pull request
/// wakes the crewmate, until it is merged or closed. It shows what the server holds; a server without `crew_prs` shows none.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/crew_prs.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/crew_triggers.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';

class WatchPrRow extends ConsumerStatefulWidget {
  const WatchPrRow({
    super.key,
    required this.url,
    required this.device,
    required this.crewmateId,
    required this.crewmateName,
    required this.triggers,
  });

  final String url;
  final MacDevice device;
  final String crewmateId;
  final String crewmateName;
  final List<Trigger> triggers;

  @override
  ConsumerState<WatchPrRow> createState() => _WatchPrRowState();
}

class _WatchPrRowState extends ConsumerState<WatchPrRow> {
  /// What was asked for, until the server's list says it.
  bool? _asked;
  bool _saving = false;

  Future<void> _set(({String repo, int number}) pr, bool enabled) async {
    setState(() {
      _asked = enabled;
      _saving = true;
    });
    final error = await setPrWatch(
      ref,
      widget.device,
      widget.crewmateId,
      pr.repo,
      pr.number,
      enabled,
    );
    if (!mounted) return;
    setState(() {
      _saving = false;
      if (error != null) _asked = null;
    });
    if (error != null) {
      ScaffoldMessenger.of(context).showSnackBar(problemSnackBar(error));
    }
  }

  @override
  Widget build(BuildContext context) {
    final pr = prOfUrl(widget.url);
    final cap = ref.watch(hostInfoProvider(widget.device)).value?.hasPrs;
    if (pr == null || cap != true) return const SizedBox.shrink();
    final watching = widget.triggers.any((t) {
      final k = t.kind;
      return k is GithubTrigger &&
          k.extra['pr'] == pr.number &&
          k.repo.toLowerCase() == pr.repo.toLowerCase();
    });
    final on = _asked ?? watching;
    final c = AtlasColors.of(context);
    final l10n = context.l10n;
    return SwitchListTile(
      contentPadding: EdgeInsets.zero,
      title: Text(l10n.mobile_crew_prs_watch),
      subtitle: Text(
        on
            ? l10n.mobile_crew_prs_watch_on(widget.crewmateName)
            : l10n.mobile_crew_prs_watch_off,
        style: TextStyle(color: c.muted),
      ),
      value: on,
      onChanged: _saving ? null : (v) => _set(pr, v),
    );
  }
}
