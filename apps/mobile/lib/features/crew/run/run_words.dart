/// What a call is, in words: the live row, the step lines and the picture captions say the same ones.
library;

import 'package:atlas_mobile/core/protocol/crew_run.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// The file or command of a call, short: a path is its file name.
String subjectOf(ToolRow r) {
  final s = r.object ?? r.summary ?? r.tool;
  return switch (r.verb) {
    'read' || 'edit' || 'write' => s.split('/').last,
    _ => s,
  };
}

/// "Reading checkout.ts".
String doingText(AppLocalizations l, ToolRow r) {
  final s = subjectOf(r);
  return switch (r.verb) {
    'read' => l.mobile_crew_activity_reading(s),
    'edit' => l.mobile_crew_activity_editing(s),
    'write' => l.mobile_crew_activity_writing_file(s),
    'run' => l.mobile_crew_activity_running(s),
    'search' => l.mobile_crew_activity_searching(s),
    'fetch' => l.mobile_crew_activity_fetching(s),
    'browse' => l.mobile_crew_activity_browsing(s),
    'delegate' => l.mobile_crew_activity_delegating(s),
    'plan' => l.mobile_crew_activity_planning,
    _ => l.mobile_crew_activity_using(r.tool.split('__').last),
  };
}

/// "Read checkout.ts".
String doneText(AppLocalizations l, ToolRow r) {
  final s = subjectOf(r);
  return switch (r.verb) {
    'read' => l.mobile_crew_activity_read(s),
    'edit' => l.mobile_crew_activity_edited(s),
    'write' => l.mobile_crew_activity_wrote(s),
    'run' => l.mobile_crew_activity_ran(s),
    'search' => l.mobile_crew_activity_searched(s),
    'fetch' => l.mobile_crew_activity_fetched(s),
    'browse' => l.mobile_crew_activity_browsed(s),
    'delegate' => l.mobile_crew_activity_delegated(s),
    'plan' => l.mobile_crew_activity_planned,
    _ => l.mobile_crew_activity_used(r.tool.split('__').last),
  };
}

/// [doingText] while the call runs, [doneText] after.
String callText(AppLocalizations l, ToolRow r) =>
    r.status == ToolStatus.running ? doingText(l, r) : doneText(l, r);
