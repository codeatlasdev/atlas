/// Delegation (#694): where a delegated task comes from and what a task that delegated waits for. The names are the
/// crewmates this phone listed; a task of a crewmate it has not listed is named by what it can say.
library;

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// "Delegated by Ana" for a task another crewmate handed over; `null` for any other task or a parent this phone has not listed.
String? delegatedByText(
  AppLocalizations l,
  CrewmateTask task,
  List<CrewmateEntry> crewmates,
) {
  final parent = task.delegatedFrom;
  if (parent == null) return null;
  final name = crewmates.where((c) => c.id == parent).firstOrNull?.name;
  return name == null ? null : l.mobile_crew_delegation_delegated_by(name);
}

/// "Waiting for Bruno" for a task that delegated with `wait` and has not heard back; `null` for any other task. The
/// crewmate is the one whose running task is the child, else the line says it is a delegated task.
String? waitingForText(
  AppLocalizations l,
  CrewmateTask task,
  List<CrewmateEntry> crewmates,
) {
  final child = task.waitingOnChild;
  if (child == null) return null;
  final name = crewmates
      .where((c) => c.runningTask?.id == child)
      .firstOrNull
      ?.name;
  return name == null
      ? l.mobile_crew_delegation_waiting_for_delegated
      : l.mobile_crew_delegation_waiting_for_child(name);
}
