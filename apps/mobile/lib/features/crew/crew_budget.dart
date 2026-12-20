/// Budgets that stop work (#692): the words of the budget card, of a task hostd ended for its budget, and the tag of a
/// crewmate that is over budget. The numbers are formatted for the app's language here, never by hostd.
library;

import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// `Task.error_code` of a task stopped for running past `wall_minutes_per_task`.
const wallTimeCode = 'crew.budget.wall_time';

/// `Task.error_code` of a task the owner stopped on its budget card.
const stoppedCode = 'crew.budget.stopped';

/// `Task.error_code` of a task that ended while every engine account of its crewmate was at its plan limit (#1266).
const accountsAtLimitCode = 'crew.engine.accounts_at_limit';

/// An amount of a limit in its own unit: tokens and tasks are counts, the cost is US dollars.
String budgetAmount(String locale, String limit, double n) =>
    limit == 'usd_per_day'
    ? NumberFormat.simpleCurrency(locale: locale, name: 'USD').format(n)
    : NumberFormat.decimalPattern(locale).format(n.round());

String budgetTitle(AppLocalizations l, String limit) => switch (limit) {
  'usd_per_day' => l.mobile_crew_budget_title_usd,
  'tasks_per_day' => l.mobile_crew_budget_title_tasks,
  _ => l.mobile_crew_budget_title_tokens,
};

String budgetDetail(AppLocalizations l, String locale, TaskAction a) {
  final used = budgetAmount(locale, a.limit, a.used);
  final max = budgetAmount(locale, a.limit, a.max);
  return switch (a.limit) {
    'usd_per_day' => l.mobile_crew_budget_detail_usd(used, max),
    'tasks_per_day' => l.mobile_crew_budget_detail_tasks(used, max),
    _ => l.mobile_crew_budget_detail_tokens(used, max),
  };
}

/// What a failed or cancelled task says went wrong: hostd's own endings are worded here, in the app's language;
/// anything else is the text hostd sent.
String? taskErrorText(AppLocalizations l, CrewmateTask t) {
  if (t.errorCode == wallTimeCode && t.wallMinutes != null) {
    return l.mobile_crew_budget_task_wall_time(t.wallMinutes!);
  }
  if (t.errorCode == stoppedCode) return l.mobile_crew_budget_task_stopped;
  if (t.errorCode == accountsAtLimitCode) {
    return l.mobile_crew_accounts_task_stopped;
  }
  return t.error;
}

/// "Over budget" next to a crewmate's name.
class OverBudgetBadge extends StatelessWidget {
  const OverBudgetBadge({super.key});

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: Space.sm, vertical: 2),
      decoration: BoxDecoration(
        color: c.warning.withValues(alpha: .14),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Text(
        context.l10n.mobile_crew_budget_over,
        style: Theme.of(context).textTheme.bodySmall!
            .copyWith(color: c.warning, fontWeight: FontWeight.w600),
      ),
    );
  }
}
