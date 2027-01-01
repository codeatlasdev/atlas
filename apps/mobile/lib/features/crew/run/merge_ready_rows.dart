/// The pull requests of a `merge_ready` entry under its card (#1236): a Merge for each and Merge all. The merge is always
/// this press; a row then says merging, merged or why not.
library;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/links.dart';
import 'package:atlas_mobile/core/protocol/crew_prs.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/run/attention_text.dart';
import 'package:atlas_mobile/features/crew/run/crew_run_provider.dart';

class MergeReadyRows extends ConsumerStatefulWidget {
  const MergeReadyRows({super.key, required this.item});

  final AttentionItem item;

  @override
  ConsumerState<MergeReadyRows> createState() => _MergeReadyRowsState();
}

class _MergeReadyRowsState extends ConsumerState<MergeReadyRows> {
  /// What the last press said of each pull request, by url.
  final _said = <String, Object>{};

  /// The urls whose last press could not ask GitHub.
  final _lost = <String>{};
  bool _busy = false;

  Future<void> _retry(String url) async {
    setState(() => _busy = true);
    final device = widget.item.device;
    final error = await askPrsAgain(ref, device);
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (error == null) {
        _said.remove(url);
        _lost.remove(url);
      }
    });
    if (error != null) {
      ScaffoldMessenger.of(context).showSnackBar(problemSnackBar(error));
    }
    ref.invalidate(crewAttentionProvider(device));
  }

  Future<void> _dismiss() async {
    setState(() => _busy = true);
    final device = widget.item.device;
    final error = await dismissPrs(ref, device, widget.item.entry.prs);
    if (!mounted) return;
    setState(() => _busy = false);
    if (error != null) {
      ScaffoldMessenger.of(context).showSnackBar(problemSnackBar(error));
    }
    ref.invalidate(crewAttentionProvider(device));
  }

  Future<void> _merge(List<ReadyPr> prs) async {
    setState(() => _busy = true);
    final l10n = context.l10n;
    final device = widget.item.device;
    for (final p in prs) {
      setState(() => _said[p.url] = l10n.mobile_crew_prs_merging);
      final said = await mergePr(ref, device, p);
      if (!mounted) return;
      if (said.code == 'unreachable') _lost.add(p.url);
      setState(
        () => _said[p.url] = switch (said.outcome) {
          'merged' => l10n.mobile_crew_prs_merged,
          'queued' => l10n.mobile_crew_prs_enqueued,
          _ => said.error ?? prBlockedText(l10n, said.code, said.detail),
        },
      );
    }
    setState(() => _busy = false);
    ref.invalidate(crewAttentionProvider(device));
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final t = Theme.of(context).textTheme;
    final l10n = context.l10n;
    final prs = widget.item.entry.prs;
    final ready = [
      for (final p in prs)
        if (p.mergeable) p,
    ];
    return Padding(
      padding: const EdgeInsets.fromLTRB(Space.md, 0, Space.md, Space.sm),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final p in prs) ...[
            const SizedBox(height: Space.sm),
            Text(
              '#${p.number} ${p.title}',
              style: t.bodyMedium!.copyWith(color: c.text),
            ),
            Text(
              [
                p.crewmateName,
                if (p.gate == 'passed') l10n.mobile_crew_prs_gate_passed,
                if ((p.checks ?? 0) > 0) l10n.mobile_crew_prs_checks(p.checks!),
              ].join(' · '),
              style: t.bodySmall!.copyWith(color: c.muted),
            ),
            if (_said[p.url] != null || p.blocker != null)
              Semantics(
                liveRegion: true,
                child: ProblemLine(
                  _said[p.url] ??
                      prBlockedText(l10n, p.blocker!, p.blockerDetail),
                  style: t.bodySmall!.copyWith(color: c.warning),
                ),
              ),
            if (p.blocker == 'unreachable' || _lost.contains(p.url))
              TextButton(
                onPressed: _busy ? null : () => _retry(p.url),
                child: Text(l10n.common_action_retry),
              )
            else if (!p.canMerge)
              TextButton(
                onPressed: () => openLink(Uri.parse(p.url)),
                child: Text(l10n.mobile_crew_prs_on_github),
              )
            else if (p.blocker == null)
              TextButton(
                onPressed: _busy ? null : () => _merge([p]),
                child: Text(l10n.mobile_crew_prs_merge),
              ),
          ],
          if (ready.length > 1)
            FilledButton(
              onPressed: _busy ? null : () => _merge(ready),
              child: Text(l10n.mobile_crew_prs_merge_all),
            ),
          TextButton(
            onPressed: _busy ? null : _dismiss,
            child: Text(l10n.mobile_crew_prs_dismiss),
          ),
        ],
      ),
    );
  }
}
