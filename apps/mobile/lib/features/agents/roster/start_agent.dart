/// Starting an agent from the Agents tab: on which computer, in which project, with which engine, and the first
/// message. A computer with one list starts a chat; an older one starts the agent in a terminal, as before.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/agent_registry.dart';
import 'package:atlas_mobile/core/protocol/chat_wire.dart' show oneAgentCap;
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/core/ui/route_page.dart';
import 'package:atlas_mobile/features/agents/agents_provider.dart';
import 'package:atlas_mobile/features/chat/chat_screen.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/chat/outbox.dart';
import 'package:atlas_mobile/features/projects/projects_provider.dart';

/// Opens the sheet and, once the computer started the agent, its chat.
Future<void> startAgent(BuildContext context, List<MacDevice> devices) async {
  final started = await showModalBottomSheet<Widget>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    backgroundColor: AtlasColors.of(context).overlay,
    builder: (_) => _Start(devices),
  );
  if (started == null || !context.mounted) return;
  await pushScreen<void>(context, started, root: true);
}

class _Start extends ConsumerStatefulWidget {
  const _Start(this.devices);
  final List<MacDevice> devices;

  @override
  ConsumerState<_Start> createState() => _StartState();
}

class _StartState extends ConsumerState<_Start> {
  final _words = TextEditingController();
  late MacDevice _device = widget.devices.first;
  String? _project;
  String? _agent;
  bool _busy = false;
  Object? _error;

  @override
  void dispose() {
    _words.dispose();
    super.dispose();
  }

  Future<void> _go(String project, String agent) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final text = _words.text.trim();
    Object? failure;
    try {
      final mux = await requireMuxOf(ref, _device);
      final chats = mux.caps.contains(oneAgentCap);
      final reply = await mux.call(chats ? 'chat_open' : 'agent_launch', {
        'project': project,
        'agent': agent,
        if (!chats && text.isNotEmpty) 'prompt': text,
      });
      if (reply['ok'] != true) {
        failure = HostRefusal.fromReply(reply, computer: true);
      } else {
        final data = (reply['data'] as Map).cast<String, dynamic>();
        final Widget screen;
        if (chats) {
          final conversation = data['conversation'] as String;
          if (text.isNotEmpty) {
            await ref
                .read(outboxProvider.notifier)
                .add(
                  _device,
                  Outgoing(
                    id: newClientId(),
                    to: (
                      kind: TargetKind.chat,
                      node: _device.nodeId,
                      id: conversation,
                    ),
                    text: text,
                  ),
                );
          }
          screen = ChatScreen.chat(device: _device, conversation: conversation);
        } else {
          final now = DateTime.now().millisecondsSinceEpoch;
          screen = ChatScreen.terminal(
            device: _device,
            paneKey: data['pane'] as String,
            initial: AgentStatus(
              state: 'working',
              agent: agent,
              prompt: text.isEmpty ? null : text,
              updatedAt: now,
              stateStartedAt: now,
            ),
            title: agentLabel(phoneL10n(), agent),
          );
        }
        if (mounted) return Navigator.of(context).pop(screen);
        return;
      }
    } on DeviceUnavailable catch (e) {
      failure = e.message;
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      _error = failure;
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final projectsRead = ref.watch(projectListProvider(_device));
    final projects = [
      for (final p in projectsRead.value ?? const <ProjectInfo>[])
        if (p.isProject) p,
    ];
    final agentsRead = ref.watch(installedAgentsProvider(_device));
    final agents = [
      for (final a in agentsRead.value ?? const <AgentIntegration>[])
        if (builtinAgentOf(a.id)?.chats ?? false) a,
    ];
    final project = projects.any((p) => p.id == _project)
        ? _project
        : projects.firstOrNull?.id;
    final agent = agents.any((a) => a.id == _agent)
        ? _agent
        : agents.firstOrNull?.id;
    final failure = _error ?? projectsRead.error ?? agentsRead.error;
    final loading = projectsRead.isLoading || agentsRead.isLoading;

    Widget heading(String text) => Padding(
      padding: const EdgeInsets.only(top: Space.md, bottom: Space.xs),
      child: Text(text, style: Theme.of(context).textTheme.titleSmall),
    );
    Widget chips(
      List<(String, String, Widget?)> all,
      String? picked,
      void Function(String) pick,
    ) => Wrap(
      spacing: Space.sm,
      runSpacing: Space.sm,
      children: [
        for (final (id, label, avatar) in all)
          ChoiceChip(
            avatar: avatar,
            label: Text(label),
            selected: id == picked,
            showCheckmark: false,
            onSelected: (_) => setState(() => pick(id)),
          ),
      ],
    );

    // The computer's own crewmates and those of the crew servers behind it.
    final crew = [
      for (final d in ref.watch(crewDevicesProvider).value ?? [_device])
        if (d == _device || d.via == _device)
          for (final m
              in ref.watch(crewProvider(d)).value?.crewmates ?? const [])
            if (!m.isArchived) (d, m),
    ];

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
                l.mobile_chat_start_title,
                style: Theme.of(context).textTheme.titleLarge,
              ),
              if (widget.devices.length > 1) ...[
                heading(l.mobile_chat_start_computer),
                chips(
                  [for (final d in widget.devices) (d.nodeId, d.name, null)],
                  _device.nodeId,
                  (id) => _device = widget.devices.firstWhere(
                    (d) => d.nodeId == id,
                  ),
                ),
              ],
              if (crew.isNotEmpty) ...[
                heading(l.mobile_chat_start_crewmate),
                Wrap(
                  spacing: Space.sm,
                  runSpacing: Space.sm,
                  children: [
                    for (final (d, m) in crew)
                      ActionChip(
                        label: Text(m.name),
                        onPressed: () => Navigator.of(
                          context,
                        ).pop(ChatScreen.crewmate(device: d, crewmateId: m.id)),
                      ),
                  ],
                ),
              ],
              heading(l.mobile_chat_start_project),
              if (projects.isEmpty && !loading)
                Text(
                  l.mobile_chat_start_no_project(_device.name),
                  style: TextStyle(color: c.muted),
                )
              else
                chips(
                  [for (final p in projects) (p.id, p.name, null)],
                  project,
                  (id) => _project = id,
                ),
              heading(l.mobile_chat_start_engine),
              if (agents.isEmpty && !loading)
                Text(
                  l.mobile_chat_start_no_engine(_device.name),
                  style: TextStyle(color: c.muted),
                )
              else
                chips(
                  [
                    for (final a in agents)
                      (a.id, a.label, AgentLogo(a.id, size: 18)),
                  ],
                  agent,
                  (id) => _agent = id,
                ),
              const SizedBox(height: Space.md),
              TextField(
                controller: _words,
                minLines: 2,
                maxLines: 6,
                textCapitalization: TextCapitalization.sentences,
                decoration: InputDecoration(
                  hintText: l.mobile_chat_start_message,
                ),
              ),
              if (failure != null) ProblemLine(failure, computer: _device.name),
              const SizedBox(height: Space.sm),
              FilledButton(
                onPressed: _busy || project == null || agent == null
                    ? null
                    : () => _go(project, agent),
                child: Text(l.mobile_chat_start_go),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
