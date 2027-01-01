import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agent_info.dart';
import 'package:atlas_mobile/features/agents/now.dart';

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
