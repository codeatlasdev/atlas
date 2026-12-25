import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/multiplexer.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/projects/worktree.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';

/// A freshly launched agent: its pane key (and the agent id it runs).
typedef LaunchedAgent = ({String pane, String agent});

/// Pick an installed agent, optionally write its first prompt, launch it in [projectId].
/// Pops with the launched agent; a failed launch stays open with the error inline.
Future<LaunchedAgent?> showAgentLauncher(
  BuildContext context, {
  required MacDevice device,
  required String projectId,
}) => showModalBottomSheet<LaunchedAgent>(
  context: context,
  isScrollControlled: true,
  showDragHandle: true,
  backgroundColor: AtlasColors.of(context).overlay,
  builder: (_) => _Launcher(device: device, projectId: projectId),
);

class _Launcher extends ConsumerStatefulWidget {
  const _Launcher({required this.device, required this.projectId});
  final MacDevice device;
  final String projectId;

  @override
  ConsumerState<_Launcher> createState() => _LauncherState();
}

class _LauncherState extends ConsumerState<_Launcher> {
  final _prompt = TextEditingController();
  String? _agent;

  /// The worktree to start in (`null` = the project's main checkout).
  String? _worktree;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _prompt.dispose();
    super.dispose();
  }

  Future<void> _launch(String agent) async {
    final Multiplexer mux;
    try {
      mux = await requireMuxOf(ref, widget.device);
    } on DeviceUnavailable catch (e) {
      if (mounted) setState(() => _error = e.message);
      return;
    }
    HapticFeedback.lightImpact();
    setState(() {
      _busy = true;
      _error = null;
    });
    final text = _prompt.text.trim();
    final resp = await mux.call('agent_launch', {
      'project': widget.projectId,
      'agent': agent,
      if (text.isNotEmpty) 'prompt': text,
      'worktree': ?_worktree,
    });
    if (!mounted) return;
    final data = resp['data'];
    final pane = resp['ok'] == true && data is Map
        ? data['pane'] as String?
        : null;
    if (pane == null) {
      setState(() {
        _busy = false;
        _error = resp['ok'] == true
            ? context.l10n.mobile_agents_agent_launcher_could_not_launch_agent
            : problemLine(
                context.l10n,
                HostRefusal.fromReply(resp, computer: true),
                computer: widget.device.name,
              );
      });
      return;
    }
    Navigator.pop(context, (pane: pane, agent: agent));
  }

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final installed = ref.watch(installedAgentsProvider(widget.device));
    final list = installed.value;
    final worktrees = ref
        .watch(
          worktreesProvider((
            device: widget.device,
            projectId: widget.projectId,
          )),
        )
        .value
        ?.worktrees;
    // The agent to start: the user's pick, else the first that reports to Atlas.
    final selected =
        _agent ?? (list?.isNotEmpty == true ? list!.first.id : null);
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(Space.lg, 0, Space.lg, Space.lg),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                context.l10n.mobile_agents_agent_launcher_new_agent,
                style: Theme.of(context).textTheme.titleMedium,
              ),
              const SizedBox(height: Space.md),
              if (list == null && installed.isLoading)
                const Padding(
                  padding: EdgeInsets.all(Space.lg),
                  child: Center(child: CircularProgressIndicator()),
                )
              else if (list == null)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.lg),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(
                        errorText(
                          installed.error ??
                              context
                                  .l10n
                                  .mobile_agents_agent_launcher_could_not_read_agents,
                        ),
                        style: TextStyle(color: c.error, height: 1.4),
                      ),
                      const SizedBox(height: Space.md),
                      OutlinedButton(
                        onPressed: () => ref.invalidate(
                          installedAgentsProvider(widget.device),
                        ),
                        child: Text(context.l10n.mobile_crew_run_retry),
                      ),
                    ],
                  ),
                )
              else if (list.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: Space.lg),
                  child: Text(
                    context
                        .l10n
                        .mobile_agents_agent_launcher_no_agent_found_computer,
                    style: TextStyle(color: c.muted, height: 1.4),
                  ),
                )
              else ...[
                LayoutBuilder(
                  builder: (context, box) => Wrap(
                    spacing: Space.sm,
                    runSpacing: Space.sm,
                    children: [
                      for (final a in list)
                        _AgentChoice(
                          agent: a,
                          selected: a.id == selected,
                          maxWidth: box.maxWidth,
                          onTap: _busy
                              ? null
                              : () => setState(() => _agent = a.id),
                        ),
                    ],
                  ),
                ),
                if (worktrees != null && worktrees.length > 1) ...[
                  const SizedBox(height: Space.md),
                  Text(
                    context.l10n.mobile_agents_agent_launcher_where,
                    style: Theme.of(context).textTheme.bodySmall!
                        .copyWith(color: c.muted),
                  ),
                  const SizedBox(height: Space.xs),
                  Wrap(
                    spacing: Space.sm,
                    runSpacing: Space.sm,
                    children: [
                      for (final w in worktrees)
                        ChoiceChip(
                          // i18n-ignore: git branch name
                          label: Text(w.main ? 'main' : w.name),
                          selected: (_worktree ?? worktrees.first.id) == w.id,
                          onSelected: _busy
                              ? null
                              : (_) => setState(
                                  () => _worktree = w.main ? null : w.id,
                                ),
                        ),
                    ],
                  ),
                ],
                const SizedBox(height: Space.md),
                TextField(
                  controller: _prompt,
                  minLines: 3,
                  maxLines: 6,
                  enabled: !_busy,
                  textCapitalization: TextCapitalization.sentences,
                  decoration: InputDecoration(
                    hintText: context
                        .l10n
                        .mobile_agents_agent_launcher_first_prompt_optional,
                    filled: true,
                    fillColor: c.ground,
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(Space.radius),
                      borderSide: BorderSide.none,
                    ),
                  ),
                ),
              ],
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: Space.md),
                  child: Text(
                    _error!,
                    style: Theme.of(context).textTheme.bodyMedium!
                        .copyWith(color: c.error),
                  ),
                ),
              const SizedBox(height: Space.lg),
              FilledButton.icon(
                onPressed: _busy || selected == null
                    ? null
                    : () => _launch(selected),
                icon: _busy
                    ? const SizedBox.square(
                        dimension: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.rocket_launch_outlined, size: 18),
                label: Text(
                  _busy
                      ? context.l10n.mobile_agents_agent_launcher_starting
                      : context.l10n.mobile_agents_agent_launcher_start_agent,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _AgentChoice extends StatelessWidget {
  const _AgentChoice({
    required this.agent,
    required this.selected,
    required this.maxWidth,
    required this.onTap,
  });

  final AgentIntegration agent;
  final bool selected;

  /// The row the choice sits in: a long label ellipsizes instead of overflowing it.
  final double maxWidth;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final ok = agent.state == 'ok';
    return Semantics(
      button: true,
      selected: selected,
      label: agent.label,
      child: InkWell(
        borderRadius: BorderRadius.circular(Space.radius),
        onTap: onTap,
        child: AnimatedContainer(
          duration: Motion.fast,
          padding: const EdgeInsets.symmetric(
            horizontal: Space.md,
            vertical: Space.sm + 2,
          ),
          decoration: BoxDecoration(
            color: selected ? c.accent.withValues(alpha: .14) : c.base,
            border: Border.all(color: selected ? c.accent : c.borderSubtle),
            borderRadius: BorderRadius.circular(Space.radius),
          ),
          // Never wider than the sheet: a long agent label ellipsizes.
          child: ConstrainedBox(
            constraints: BoxConstraints(
              // The decoration's padding and border come off the row's width.
              maxWidth: math.max(0, maxWidth - 2 * Space.md - 2),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                AgentLogo(agent.id, size: 28),
                const SizedBox(width: Space.sm + 2),
                Flexible(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        agent.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontWeight: FontWeight.w600),
                      ),
                      if (!ok)
                        Text(
                          context.l10n.mobile_agents_agent_launcher_hooks_off,
                          style: Theme.of(context).textTheme.labelSmall!
                              .copyWith(color: c.warning),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
