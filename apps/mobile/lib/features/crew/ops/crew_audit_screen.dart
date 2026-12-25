/// The audit of a crewmate (tool calls, approvals, task lifecycle, setting changes) or of the crew itself
/// (crewmates created or removed, pause and resume): what the desktop's Settings → Audit shows, newest first,
/// filtered by kind. Tapping an entry opens it whole with a Copy button.
library;

import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/protocol/crew_audit_chain.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/async_view.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/core/ui/problem.dart';

class CrewAuditScreen extends ConsumerStatefulWidget {
  /// [crewmateId] null reads the crew-wide log.
  const CrewAuditScreen({
    super.key,
    required this.device,
    this.crewmateId,
    required this.title,
  });

  final MacDevice device;
  final String? crewmateId;

  /// Whose audit: the crewmate's name, or the crew server's.
  final String title;

  @override
  ConsumerState<CrewAuditScreen> createState() => _CrewAuditScreenState();
}

class _CrewAuditScreenState extends ConsumerState<CrewAuditScreen> {
  AuditGroup? _group;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final scope = (device: widget.device, crewmateId: widget.crewmateId);
    final audit = ref.watch(auditProvider(scope));
    return Scaffold(
      appBar: AppBar(
        title: Text(context.l10n.mobile_crew_audit_screen_audit),
        actions: [
          IconButton(
            tooltip: context.l10n.mobile_app_refresh,
            icon: const Icon(Icons.refresh_rounded),
            onPressed: () => ref.invalidate(auditProvider(scope)),
          ),
        ],
      ),
      body: AsyncView(
        value: audit,
        errorTitle: context.l10n.mobile_crew_audit_screen_couldn_t_read_audit,
        onRetry: () => ref.invalidate(auditProvider(scope)),
        data: (entries) {
          final shown = filterAudit(entries, _group);
          // The crew-wide log has none of the crewmate kinds to filter by.
          final filterable = widget.crewmateId != null;
          return ListView(
            padding: const EdgeInsets.fromLTRB(
              Space.lg,
              Space.sm,
              Space.lg,
              Space.xxl,
            ),
            children: [
              _ChainBanner(scope: scope),
              Text(
                widget.crewmateId == null
                    ? context.l10n.mobile_crew_audit_screen_every_change_crew(
                        widget.title,
                      )
                    : context.l10n
                          .mobile_crew_audit_screen_everything_ran_asked_run(
                            widget.title,
                          ),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: c.muted),
              ),
              if (filterable) ...[
                const SizedBox(height: Space.md),
                _Filters(
                  value: _group,
                  onChanged: (g) => setState(() => _group = g),
                ),
              ],
              const SizedBox(height: Space.md),
              if (shown.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.xxl),
                  child: Text(
                    _group == null
                        ? context
                              .l10n
                              .mobile_crew_audit_screen_nothing_recorded_yet
                        : context.l10n
                              .mobile_crew_audit_screen_nothing_recorded_under(
                                _group!.labelIn(context.l10n),
                              ),
                    textAlign: TextAlign.center,
                    style: TextStyle(color: c.muted),
                  ),
                )
              else
                for (final e in shown)
                  _EntryRow(entry: e, onTap: () => _open(e)),
            ],
          );
        },
      ),
    );
  }

  void _open(AuditEntry e) {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => _EntrySheet(entry: e),
    );
  }
}

class _Filters extends StatelessWidget {
  const _Filters({required this.value, required this.onChanged});
  final AuditGroup? value;
  final void Function(AuditGroup?) onChanged;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          AtlasChip(
            context.l10n.mobile_crew_audit_screen_all,
            tone: c.accent,
            outlined: true,
            selected: value == null,
            onTap: () => onChanged(null),
          ),
          for (final g in AuditGroup.values) ...[
            const SizedBox(width: Space.sm),
            AtlasChip(
              g.labelIn(context.l10n),
              tone: c.accent,
              outlined: true,
              selected: value == g,
              onTap: () => onChanged(g),
            ),
          ],
        ],
      ),
    );
  }
}

String _time(int ts) {
  final d = DateTime.fromMillisecondsSinceEpoch(ts * 1000);
  String two(int n) => n.toString().padLeft(2, '0');
  return '${d.year}-${two(d.month)}-${two(d.day)} ${two(d.hour)}:${two(d.minute)}:${two(d.second)}';
}

class _EntryRow extends StatelessWidget {
  const _EntryRow({required this.entry, required this.onTap});
  final AuditEntry entry;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return AtlasCard(
      onTap: onTap,
      margin: const EdgeInsets.only(bottom: Space.sm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            entry.summaryIn(context.l10n),
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(color: c.text, height: 1.35),
          ),
          const SizedBox(height: Space.xs),
          Text(
            '${_time(entry.ts)} · ${auditKindLabelIn(context.l10n, entry.kind)}',
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
        ],
      ),
    );
  }
}

class _EntrySheet extends StatelessWidget {
  const _EntrySheet({required this.entry});
  final AuditEntry entry;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Padding(
      padding: const EdgeInsets.all(Space.lg),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            auditKindLabelIn(context.l10n, entry.kind),
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 2),
          Text(
            _time(entry.ts),
            style: Theme.of(context).textTheme.bodySmall!
                .copyWith(color: c.muted),
          ),
          const SizedBox(height: Space.md),
          Flexible(
            child: SingleChildScrollView(
              child: SelectableText(
                const JsonEncoder.withIndent('  ').convert(entry.raw),
                style: Theme.of(context).textTheme.bodySmall!.copyWith(
                  fontFamily: monoFamily,
                  fontFamilyFallback: monoFallback,
                  color: c.text,
                  height: 1.4,
                ),
              ),
            ),
          ),
          const SizedBox(height: Space.md),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton.icon(
                icon: const Icon(Icons.copy_rounded, size: 16),
                label: Text(context.l10n.common_action_copy),
                onPressed: () {
                  Clipboard.setData(ClipboardData(text: entry.copyText));
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(
                      content: Text(context.l10n.mobile_crew_invite_copied),
                    ),
                  );
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}

/// The chain of the audit (R14): a loud banner when the server no longer holds a line this phone pinned (its history
/// was cut or rewritten), and a Verify button that asks the server to check the hash chain of this log.
class _ChainBanner extends ConsumerStatefulWidget {
  const _ChainBanner({required this.scope});
  final AuditScope scope;

  @override
  ConsumerState<_ChainBanner> createState() => _ChainBannerState();
}

class _ChainBannerState extends ConsumerState<_ChainBanner> {
  bool _verify = false;

  /// Accepting is two steps: the person sees what they are accepting, then confirms.
  bool _confirming = false;

  /// What the dialog shows is what is accepted: a change that arrives while it is open waits for the next look.
  List<ChainChange> _snapshot = const [];
  Object? _acceptError;

  String _statusLabel(ChainChange x) {
    final l = context.l10n;
    return switch (x.status) {
      'changed' => l.mobile_crew_audit_chain_status_changed,
      'shorter' => l.mobile_crew_audit_chain_status_shorter,
      'aged_out' => l.mobile_crew_audit_chain_status_aged_out,
      'too_long' => l.mobile_crew_audit_chain_status_too_long,
      'contradicted' when x.lineSeq == null =>
        l.mobile_crew_audit_chain_notice_deleted_more,
      'contradicted' => l.mobile_crew_audit_chain_notice_deleted_alive(
        x.log.replaceFirst('crewmate:', ''),
      ),
      _ => l.mobile_crew_audit_chain_status_key_changed,
    };
  }

  String _short(String h) => h.length > 12 ? h.substring(0, 12) : h;

  /// What the accept dialog says of one row: the history it replaces, the deletion line it calls false (with its seq), or
  /// the overflow.
  String _acceptRow(ChainChange x) {
    final l = context.l10n;
    if (x.status == 'contradicted') {
      return x.lineSeq == null
          ? l.mobile_crew_audit_chain_accept_more_row
          : x.headSeq == null
          ? l.mobile_crew_audit_chain_accept_deleted_row_no_pin(
              x.log.replaceFirst('crewmate:', ''),
              x.lineSeq!,
            )
          : l.mobile_crew_audit_chain_accept_deleted_row(
              x.log.replaceFirst('crewmate:', ''),
              x.lineSeq!,
            );
    }
    if (x.headSeq == null) return '${x.log}\n${_statusLabel(x)}';
    return '${l.mobile_crew_audit_chain_accept_row(x.log, x.seq, _short(x.hash), x.headSeq!, _short(x.headHash ?? ''))}\n${_statusLabel(x)}';
  }

  Future<void> _accept(List<ChainChange> changes) async {
    try {
      await acceptAuditHistory(ref, widget.scope, changes);
      if (mounted) setState(() => _confirming = false);
    } on Object catch (e) {
      if (mounted) setState(() => _acceptError = e);
    }
  }

  String _summary(ChainReport r) {
    final l = context.l10n;
    return switch (r.status) {
      ChainStatus.ok =>
        r.completeFromStart
            ? l.mobile_crew_audit_chain_ok_from_start
            : l.mobile_crew_audit_chain_ok,
      ChainStatus.partial => l.mobile_crew_audit_chain_partial(
        r.unchainedFrom ?? 0,
        r.unchainedTo ?? 0,
      ),
      ChainStatus.broken => l.mobile_crew_audit_chain_broken(r.firstBreak ?? 0),
      ChainStatus.empty => l.mobile_crew_audit_chain_empty,
    };
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final scope = widget.scope;
    final info = ref.watch(hostInfoProvider(scope.device)).value;
    if (info == null || !info.hasAuditChain) return const SizedBox.shrink();
    final changes = ref.watch(auditChainProvider(scope)).value ?? const [];
    final result = _verify ? ref.watch(auditVerifyProvider(scope)) : null;
    final reports = result?.value?.logs ?? const <ChainReport>[];
    final shown = reports.isEmpty
        ? null
        : reports.firstWhere(
            (r) => r.status == ChainStatus.broken,
            orElse: () => reports.first,
          );
    return Padding(
      padding: const EdgeInsets.only(bottom: Space.md),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final b
              in ref.watch(auditBehindProvider(scope)).value ??
                  const <({String log, int gap})>[])
            Padding(
              padding: const EdgeInsets.only(bottom: Space.sm),
              child: Text(
                context.l10n.mobile_crew_audit_chain_behind(b.log, b.gap),
                style: TextStyle(color: c.error),
              ),
            ),
          for (final n
              in ref.watch(auditNoticesProvider(scope)).value ??
                  const <ChainNotice>[])
            Padding(
              padding: const EdgeInsets.only(bottom: Space.sm),
              child: Text(
                n.unproven
                    ? context.l10n
                          .mobile_crew_audit_chain_notice_deleted_unproven(
                            n.log.replaceFirst('crewmate:', ''),
                          )
                    : context.l10n.mobile_crew_audit_chain_notice_deleted(
                        n.log.replaceFirst('crewmate:', ''),
                      ),
                style: TextStyle(color: n.unproven ? c.error : c.muted),
              ),
            ),
          if (changes.isNotEmpty)
            AtlasCard(
              margin: const EdgeInsets.only(bottom: Space.sm),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    context.l10n.mobile_crew_audit_chain_changed(
                      _time(
                        changes
                            .map((x) => x.since)
                            .reduce((a, b) => a < b ? a : b),
                      ),
                    ),
                    style: TextStyle(
                      color: c.error,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  TextButton(
                    onPressed: () => setState(() {
                      if (!_confirming) _snapshot = changes;
                      _confirming = !_confirming;
                    }),
                    child: Text(context.l10n.mobile_crew_audit_chain_accept),
                  ),
                  if (_confirming) ...[
                    Text(
                      context.l10n.mobile_crew_audit_chain_accept_title,
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                    for (final x in _snapshot)
                      Text(_acceptRow(x), style: TextStyle(color: c.muted)),
                    Text(
                      context.l10n.mobile_crew_audit_chain_accept_hint,
                      style: TextStyle(color: c.muted),
                    ),
                    if (_acceptError != null)
                      ProblemLine(
                        _acceptError!,
                        style: TextStyle(color: c.error),
                      ),
                    Row(
                      children: [
                        TextButton(
                          onPressed: () => _accept(_snapshot),
                          child: Text(
                            context.l10n.mobile_crew_audit_chain_accept_confirm,
                          ),
                        ),
                        TextButton(
                          onPressed: () => setState(() => _confirming = false),
                          child: Text(context.l10n.common_action_cancel),
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            )
          else
            for (final a
                in (ref.watch(auditAcceptedProvider(scope)).value ??
                        const <AcceptedHistory>[])
                    .take(3))
              Text(
                context.l10n.mobile_crew_audit_chain_accepted_before(
                  a.log,
                  a.seq,
                  _time(a.at),
                ),
                style: TextStyle(color: c.muted),
              ),
          Row(
            children: [
              Expanded(
                child: Text(
                  shown == null ? '' : _summary(shown),
                  style: TextStyle(
                    color: shown?.status == ChainStatus.broken
                        ? c.error
                        : c.muted,
                  ),
                ),
              ),
              TextButton(
                onPressed: () {
                  setState(() => _verify = true);
                  ref.invalidate(auditVerifyProvider(scope));
                },
                child: Text(context.l10n.mobile_crew_audit_chain_verify),
              ),
            ],
          ),
          if (result?.value?.keysExposed ?? false)
            Text(
              context.l10n.mobile_crew_audit_chain_exposed,
              style: TextStyle(color: c.muted),
            ),
        ],
      ),
    );
  }
}
