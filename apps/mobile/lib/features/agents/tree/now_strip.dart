import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/now.dart';
import 'package:atlas_mobile/features/agents/tree/strip_decoration.dart';

/// The colour of what a [NowAct] says.
Color nowColor(AtlasColors c, NowTone tone) => switch (tone) {
  NowTone.working => c.accent,
  NowTone.needsYou => c.warning,
  NowTone.done => c.success,
  NowTone.failed => c.error,
  NowTone.quiet => c.muted,
};

/// `3m` while it goes on, `4m ago` once it ended; empty when unknown.
String nowSince(AppLocalizations l, NowAct act) =>
    act.running ? elapsed(act.sinceMs) : agoText(l, act.sinceMs);

/// The one line that says what is happening: the act and since when. Always there, so the thread never
/// moves under it. A tap, when [onTap] is set, opens the totals.
class NowStrip extends StatefulWidget {
  const NowStrip({super.key, required this.act, this.onTap});

  final NowAct act;
  final VoidCallback? onTap;

  @override
  State<NowStrip> createState() => _NowStripState();
}

class _NowStripState extends State<NowStrip> {
  /// Re-reads the clock each second while it goes on.
  Timer? _tick;

  void _sync() {
    if (widget.act.running && widget.act.sinceMs > 0) {
      _tick ??= Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted) setState(() {});
      });
    } else {
      _tick?.cancel();
      _tick = null;
    }
  }

  @override
  void initState() {
    super.initState();
    _sync();
  }

  @override
  void didUpdateWidget(NowStrip old) {
    super.didUpdateWidget(old);
    _sync();
  }

  @override
  void dispose() {
    _tick?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final act = widget.act;
    final since = nowSince(context.l10n, act);
    final theme = Theme.of(context).textTheme;
    return InkWell(
      onTap: widget.onTap,
      child: Container(
        width: double.infinity,
        constraints: const BoxConstraints(minHeight: 44),
        padding: const EdgeInsets.symmetric(
          horizontal: Space.lg,
          vertical: Space.sm,
        ),
        decoration: stripDecoration(c),
        child: Row(
          children: [
            StatusDot(
              color: nowColor(c, act.tone),
              pulse: act.running,
              size: 8,
            ),
            const SizedBox(width: Space.sm),
            Expanded(
              child: Text(
                act.text,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: theme.bodyMedium!.copyWith(color: c.text),
              ),
            ),
            if (since.isNotEmpty) ...[
              const SizedBox(width: Space.sm),
              Text(
                since,
                style: theme.bodySmall!.copyWith(
                  color: c.muted,
                  fontFeatures: const [FontFeature.tabularFigures()],
                ),
              ),
            ],
            if (widget.onTap != null)
              Icon(Icons.chevron_right_rounded, size: 16, color: c.faint),
          ],
        ),
      ),
    );
  }
}
