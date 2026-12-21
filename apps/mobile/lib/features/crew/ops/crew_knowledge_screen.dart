/// Organization memory (#699) of one crew server: the records crewmates proposed and the owner wrote, who wrote each
/// (the crewmate and its task, hostd's word), what waits for a decision, and what a crewmate's record becomes per scope.
/// Decisions need the `act` scope, so a read-only phone sees the records and its buttons are refused with the reason.
/// A record a stranger's text led to stays marked even when approved: crewmates read it as untrusted text.
library;

import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_knowledge.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/ops/crew_knowledge_provider.dart';

/// "The whole crew", "Group Payments", "Only Alice": what a scope is called. An id that resolves to nothing says it is gone.
String knowledgeScopeText(
  AppLocalizations l,
  KnowledgeList list,
  String scope,
) {
  final label = list.labelOf(scope);
  return switch (scopeKindOf(scope)) {
    ScopeKind.crew => l.mobile_crew_knowledge_scope_crew,
    ScopeKind.team =>
      label == null
          ? l.mobile_crew_knowledge_scope_team_gone
          : l.mobile_crew_knowledge_scope_team(label),
    ScopeKind.project => l.mobile_crew_knowledge_scope_project(
      label ?? scope.replaceFirst('project:', ''),
    ),
    ScopeKind.crewmate =>
      label == null
          ? l.mobile_crew_knowledge_scope_crewmate_gone
          : l.mobile_crew_knowledge_scope_crewmate(label),
    null => scope,
  };
}

/// Who wrote a record: the crewmate and its task, the owner, or the owner who rewrote what a crewmate wrote.
/// [nameOf] answers a crewmate's name by id, null for one that is gone.
String knowledgeSourceText(
  AppLocalizations l,
  KnowledgeRecord r,
  String? Function(String id) nameOf,
) {
  final s = r.source;
  final task = (s.task ?? '').length > 8
      ? s.task!.substring(0, 8)
      : s.task ?? '';
  switch (s.kind) {
    case 'agent':
      final name = s.crewmate == null ? null : nameOf(s.crewmate!);
      return name == null
          ? l.mobile_crew_knowledge_by_agent_gone(task)
          : l.mobile_crew_knowledge_by_agent(name, task);
    case 'system':
      return l.mobile_crew_knowledge_by_system;
    default:
      if (!s.hasPrevious) return l.mobile_crew_knowledge_by_owner;
      final first = s.previousCrewmate == null
          ? null
          : nameOf(s.previousCrewmate!);
      return l.mobile_crew_knowledge_rewritten(first ?? '?');
  }
}

class CrewKnowledgeScreen extends ConsumerStatefulWidget {
  const CrewKnowledgeScreen({super.key, required this.device});
  final MacDevice device;

  @override
  ConsumerState<CrewKnowledgeScreen> createState() => _State();
}

class _State extends ConsumerState<CrewKnowledgeScreen> {
  KnowledgeStatus _tab = KnowledgeStatus.pending;
  String? _busy;

  /// Runs one decision; a refusal (a read-only phone, a record that is gone) is said, and the list stays as it was.
  Future<void> _do(String id, Future<void> Function() change) async {
    setState(() => _busy = id);
    try {
      await change();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(e is StateError ? e.message : '$e')),
        );
      }
    } finally {
      if (mounted) setState(() => _busy = null);
    }
  }

  Future<void> _edit(KnowledgeRecord r) async {
    final text = await showDialog<String>(
      context: context,
      builder: (_) => _EditDialog(record: r),
    );
    if (text == null || text.isEmpty || text == r.text || !mounted) return;
    await _do(r.id, () => rewriteKnowledge(ref, widget.device, r.id, text));
  }

  Future<void> _delete(KnowledgeRecord r) async {
    final l = context.l10n;
    final yes = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(l.mobile_crew_knowledge_delete_title),
        content: Text(l.mobile_crew_knowledge_delete_body),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(l.common_action_cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(l.common_action_delete),
          ),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    await _do(r.id, () => decideKnowledge(ref, widget.device, r.id, 'delete'));
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final list = ref.watch(knowledgeProvider(widget.device));
    final crewmates =
        ref.watch(crewProvider(widget.device)).value?.crewmates ?? const [];
    String? nameOf(String id) =>
        crewmates.where((c) => c.id == id).firstOrNull?.name;
    return Scaffold(
      appBar: AppBar(title: Text(l.mobile_crew_knowledge_title)),
      // A server from before organization memory is not a failure: say so as a state of the screen, like Digests does
      // (the generic error view turned the sentence into "Couldn't this crew server is older..." and printed the
      // exception's class name).
      body: list.error is KnowledgeUnsupported
          ? EmptyState(
              title: l.mobile_crew_knowledge_title,
              message: l.mobile_crew_knowledge_older_server,
            )
          : AsyncView(
              value: list,
              errorTitle: l.mobile_crew_knowledge_read_failed,
              onRetry: () => ref.invalidate(knowledgeProvider(widget.device)),
              data: (data) => _body(context, data, nameOf),
            ),
    );
  }

  Widget _body(
    BuildContext context,
    KnowledgeList data,
    String? Function(String) nameOf,
  ) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final shown = data.inStatus(_tab);
    String tabText(KnowledgeStatus s) {
      final n = data.counts[s] ?? 0;
      return switch (s) {
        KnowledgeStatus.pending => l.mobile_crew_knowledge_tab_pending(n),
        KnowledgeStatus.active => l.mobile_crew_knowledge_tab_active(n),
        KnowledgeStatus.retracted => l.mobile_crew_knowledge_tab_retracted(n),
      };
    }

    return ListView(
      padding: const EdgeInsets.fromLTRB(
        Space.lg,
        Space.sm,
        Space.lg,
        Space.xxl,
      ),
      children: [
        Text(
          l.mobile_crew_knowledge_intro,
          style: Theme.of(context).textTheme.bodyMedium!
              .copyWith(color: c.muted),
        ),
        const SizedBox(height: Space.md),
        Wrap(
          spacing: Space.sm,
          children: [
            for (final s in KnowledgeStatus.values)
              ChoiceChip(
                key: Key('knowledge-tab-${s.name}'),
                label: Text(tabText(s)),
                selected: _tab == s,
                onSelected: (_) => setState(() => _tab = s),
              ),
          ],
        ),
        const SizedBox(height: Space.md),
        if (shown.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: Space.xxl),
            child: Text(
              switch (_tab) {
                KnowledgeStatus.pending =>
                  l.mobile_crew_knowledge_empty_pending,
                KnowledgeStatus.active => l.mobile_crew_knowledge_empty_active,
                KnowledgeStatus.retracted =>
                  l.mobile_crew_knowledge_empty_retracted,
              },
              textAlign: TextAlign.center,
              style: TextStyle(color: c.muted),
            ),
          )
        else
          for (final r in shown) _card(context, data, r, nameOf),
        const SizedBox(height: Space.lg),
        _policy(context, data),
      ],
    );
  }

  Widget _card(
    BuildContext context,
    KnowledgeList data,
    KnowledgeRecord r,
    String? Function(String) nameOf,
  ) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final small = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.muted);
    final busy = _busy != null;
    final expires = r.expires == null
        ? null
        : DateFormat.yMMMd(Localizations.localeOf(context).toString())
              .format(DateTime.fromMillisecondsSinceEpoch(r.expires! * 1000));
    return AtlasCard(
      key: Key('knowledge-${r.id}'),
      accent: r.taintSource == null ? null : c.warning,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            knowledgeScopeText(l, data, r.scope),
            style: small.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: Space.xs),
          Text(r.text),
          const SizedBox(height: Space.xs),
          Text(knowledgeSourceText(l, r, nameOf), style: small),
          if (r.resetReason != null)
            Text(
              // i18n-ignore: protocol, path or URL text, not prose
              r.resetReason == 'writer_deleted'
                  ? l.mobile_crew_knowledge_reason_writer_deleted
                  : l.mobile_crew_knowledge_reason_writer_moved,
              style: small.copyWith(color: c.warning),
            ),
          if (r.taintSource != null)
            Text(
              l.mobile_crew_knowledge_tainted(r.taintSource!),
              style: small.copyWith(color: c.warning),
            ),
          if (r.conflicts.isNotEmpty) ...[
            Text(
              l.mobile_crew_knowledge_conflict,
              key: Key('knowledge-conflict-${r.id}'),
              style: small.copyWith(color: c.warning),
            ),
            for (final other in r.conflicts)
              Padding(
                padding: const EdgeInsets.only(left: Space.sm),
                child: Text(other, style: small),
              ),
          ],
          if (r.supersededBy != null)
            Text(l.mobile_crew_knowledge_superseded, style: small),
          if (r.expired)
            Text(l.mobile_crew_knowledge_expired, style: small)
          else if (expires != null)
            Text(l.mobile_crew_knowledge_expires(expires), style: small),
          const SizedBox(height: Space.sm),
          Wrap(
            spacing: Space.sm,
            children: [
              if (r.status == KnowledgeStatus.pending)
                FilledButton(
                  key: Key('knowledge-approve-${r.id}'),
                  onPressed: busy
                      ? null
                      : () => _do(
                          r.id,
                          () => decideKnowledge(
                            ref,
                            widget.device,
                            r.id,
                            'approve',
                          ),
                        ),
                  child: Text(l.mobile_crew_knowledge_approve),
                ),
              if (r.status == KnowledgeStatus.retracted)
                OutlinedButton(
                  key: Key('knowledge-restore-${r.id}'),
                  onPressed: busy
                      ? null
                      : () => _do(
                          r.id,
                          () => decideKnowledge(
                            ref,
                            widget.device,
                            r.id,
                            'restore',
                          ),
                        ),
                  child: Text(l.mobile_crew_knowledge_restore),
                )
              else
                OutlinedButton(
                  key: Key('knowledge-retract-${r.id}'),
                  onPressed: busy
                      ? null
                      : () => _do(
                          r.id,
                          () => decideKnowledge(
                            ref,
                            widget.device,
                            r.id,
                            'retract',
                          ),
                        ),
                  child: Text(l.mobile_crew_knowledge_retract),
                ),
              TextButton(
                key: Key('knowledge-edit-${r.id}'),
                onPressed: busy ? null : () => _edit(r),
                child: Text(l.common_action_edit),
              ),
              TextButton(
                key: Key('knowledge-delete-${r.id}'),
                onPressed: busy ? null : () => _delete(r),
                child: Text(l.common_action_delete),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _policy(BuildContext context, KnowledgeList data) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    String kind(ScopeKind k) => switch (k) {
      ScopeKind.crew => l.mobile_crew_knowledge_kind_crew,
      ScopeKind.team => l.mobile_crew_knowledge_kind_team,
      ScopeKind.project => l.mobile_crew_knowledge_kind_project,
      ScopeKind.crewmate => l.mobile_crew_knowledge_kind_crewmate,
    };
    String mode(WriteMode m) => switch (m) {
      WriteMode.allow => l.mobile_crew_knowledge_mode_allow,
      WriteMode.review => l.mobile_crew_knowledge_mode_review,
      WriteMode.deny => l.mobile_crew_knowledge_mode_deny,
    };
    return AtlasCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            l.mobile_crew_knowledge_policy_title,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: Space.xs),
          for (final k in ScopeKind.values)
            Text(
              l.mobile_crew_knowledge_policy_line(
                kind(k),
                mode(data.write[k] ?? WriteMode.review),
              ),
            ),
          const SizedBox(height: Space.xs),
          Text(
            l.mobile_crew_knowledge_policy_hint,
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
      ),
    );
  }
}

/// The editor of one record. It owns its controller, so the field is not disposed while the dialog still closes.
class _EditDialog extends StatefulWidget {
  const _EditDialog({required this.record});
  final KnowledgeRecord record;

  @override
  State<_EditDialog> createState() => _EditDialogState();
}

class _EditDialogState extends State<_EditDialog> {
  late final _controller = TextEditingController(text: widget.record.text);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final tainted = widget.record.taintSource != null;
    return AlertDialog(
      title: Text(l.mobile_crew_knowledge_edit_title),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Rewriting makes the owner its author and clears the taint: say so before it happens.
          if (tainted)
            Padding(
              key: const Key('knowledge-edit-tainted-warning'),
              padding: const EdgeInsets.only(bottom: Space.sm),
              child: Text(
                l.mobile_crew_knowledge_edit_tainted_body,
                style: TextStyle(color: AtlasColors.of(context).warning),
              ),
            ),
          TextField(
            controller: _controller,
            maxLines: 8,
            autofocus: true,
            key: const Key('knowledge-edit-field'),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.common_action_cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(context, _controller.text.trim()),
          child: Text(
            tainted
                ? l.mobile_crew_knowledge_edit_tainted_action
                : l.common_action_save,
          ),
        ),
      ],
    );
  }
}
