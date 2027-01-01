/// The card a crewmate raises when a task is `waiting_action`: connect GitHub, give a secret
/// or a value, pick an option, sign in to an engine, approve an automation it proposes, or decide on work Atlas's guards refused.
/// Every kind is a title, an optional reason, its own body and a Submit / Cancel row; the
/// answers go out as `crewmate_action_answer`, a cancel as `crewmate_cancel`.
///
/// This file holds the state (what is typed, what is in flight, the last error) and the
/// calls; `action/` holds one body per kind.
library;

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:atlas_mobile/core/explained.dart';
import 'package:atlas_mobile/core/auth/device_auth.dart';
import 'package:atlas_mobile/core/connection/require_mux.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/protocol/host_info.dart';
import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/protocol/permission_mode.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/core/ui/problem.dart';
import 'package:atlas_mobile/features/crew/chat/action/action_parts.dart';
import 'package:atlas_mobile/features/crew/chat/action/choose_action.dart';
import 'package:atlas_mobile/features/crew/chat/action/end_user_action.dart';
import 'package:atlas_mobile/features/crew/chat/author_text.dart';
import 'package:atlas_mobile/features/crew/command_id.dart';
import 'package:atlas_mobile/features/crew/crew_budget.dart';
import 'package:atlas_mobile/core/protocol/crew_ops_models.dart'
    show engineLabels;
import 'package:atlas_mobile/features/crew/accounts/account_text.dart';
import 'package:atlas_mobile/features/crew/chat/action/engine_action.dart';
import 'package:atlas_mobile/features/crew/chat/action/github_action.dart';
import 'package:atlas_mobile/features/crew/chat/action/retry_action.dart';
import 'package:atlas_mobile/features/crew/chat/action/text_action.dart';
import 'package:atlas_mobile/features/crew/chat/action/trigger_action.dart';
import 'package:atlas_mobile/features/crew/chat/attachments.dart';
import 'package:atlas_mobile/features/crew/permissions/mode_text.dart';
import 'package:atlas_mobile/features/crew/widgets/approval_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';
import 'package:atlas_mobile/features/crew/chat/crewmate_card_frame.dart';
import 'package:atlas_mobile/features/crew/chat/image_source.dart';
import 'package:atlas_mobile/features/crew/crew_provider.dart';
import 'package:atlas_mobile/features/crew/ops/crew_ops_provider.dart';
import 'package:atlas_mobile/features/crew/ops/engine_signin.dart';
import 'package:atlas_mobile/features/crew/widgets/github_device_login.dart';

class TaskActionCard extends ConsumerStatefulWidget {
  const TaskActionCard({
    super.key,
    required this.task,
    required this.device,
    required this.crewmateId,
  });

  final CrewmateTask task;
  final MacDevice device;
  final String crewmateId;

  @override
  ConsumerState<TaskActionCard> createState() => _TaskActionCardState();
}

class _TaskActionCardState extends ConsumerState<TaskActionCard> {
  final _controller = TextEditingController();
  bool _submitting = false;
  late final _login = GithubDeviceLogin(onChanged: () => setState(() {}));

  /// A marked screenshot the owner added to a retryable card (refused / prove_ui), sent with `retry`.
  final _images = <PendingImage>[];
  Object? _error;

  /// The context and the paths of a delegation card are shown (the owner tapped the count).
  bool _detailsOpen = false;

  @override
  void dispose() {
    _controller.dispose();
    _login.dispose();
    super.dispose();
  }

  Future<void> _submit(String value) async {
    if (value.isEmpty || _submitting) return;
    setState(() {
      _submitting = true;
      _error = null;
    });
    final l = context.l10n;
    try {
      final mux = await requireMuxOf(ref, widget.device);
      // A secret is typed on the phone and stored on the crew server for good: prove it is the owner first,
      // and send nothing when they do not (or the device cannot ask).
      final action = widget.task.action;
      if (action?.kind == 'provide_secret' && !await _confirmSecret(action!)) {
        throw l.mobile_crew_chat_secret_needs_face_id;
      }
      // Images only ride on a retry (hostd refuses them on an override); big ones go up in pieces first.
      var n = 0;
      final stamp = DateTime.now().microsecondsSinceEpoch;
      final attachments = value == 'retry' && _images.isNotEmpty
          ? await toSent(
              List.of(_images),
              mux.call,
              () => '$stamp-${n++}-up', // one upload id per image
              crewmateId: widget.crewmateId,
            )
          : const <Map<String, dynamic>>[];
      // A card takes one answer, so its task names the action (never the value: it can be a secret).
      final resp = await withCommandId(
        'action:${widget.crewmateId}:${widget.task.id}',
        (commandId) => mux.call('crewmate_action_answer', {
          'id': widget.crewmateId,
          'task': widget.task.id,
          'value': value,
          if (attachments.isNotEmpty) 'attachments': attachments,
          'command_id': commandId,
        }),
      );
      if (resp['ok'] != true) throw HostRefusal.fromReply(resp);
      _controller.clear();
      _images.clear();
    } on Object catch (e) {
      // The card stays: what the server said, not a silent nothing.
      if (mounted) setState(() => _error = cardFailure(context.l10n, e));
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  /// Face ID (or the device passcode) before a secret is sent. A device that cannot ask says why, and
  /// nothing is sent.
  Future<bool> _confirmSecret(TaskAction action) async {
    try {
      return await confirmItsYou(
        context,
        ref,
        context.l10n.mobile_crew_chat_secret_confirm_reason(
          action.name ?? context.l10n.mobile_crew_chat_secret_this_secret,
        ),
      );
    } on DeviceAuthUnavailable catch (e) {
      throw context.l10n.mobile_crew_chat_secret_not_sent(e.message);
    } on Object catch (e) {
      throw explained(
        context.l10n,
        e,
        context.l10n.mobile_crew_chat_secret_face_id_unavailable,
      );
    }
  }

  Future<void> _addImages() async {
    final source = await askPhotoSource(
      context,
      libraryLabel: context.l10n.mobile_crew_chat_photo_choose_library,
    );
    if (source == null || !mounted) return;
    List<PickedImage>? picked;
    try {
      picked = await pickPhotos(context, ref, source);
    } on Object catch (e) {
      if (mounted) {
        setState(
          () => _error = Explained(
            context.l10n.mobile_crew_chat_action_card_could_not_open_picker(
              context.l10n.mobile_problem_no_words,
            ),
            '$e',
          ),
        );
      }
      return;
    }
    final got = picked;
    if (!mounted || got == null) return;
    setState(
      () => _error = takePicked(
        context.l10n,
        _images,
        got,
        limits:
            ref.read(hostInfoProvider(widget.device)).value?.limits ??
            const HostLimits(),
      ),
    );
  }

  void _submitText() {
    final v = _controller.text.trim();
    if (v.isNotEmpty) _submit(v);
  }

  Future<void> _cancel() async {
    setState(() => _error = null);
    try {
      final mux = await requireMuxOf(ref, widget.device);
      await withCommandId(
        'cancel:${widget.crewmateId}:${widget.task.id}',
        (commandId) => mux.call('crewmate_cancel', {
          'id': widget.crewmateId,
          'task': widget.task.id,
          'command_id': commandId,
        }),
      );
    } on DeviceUnavailable catch (e) {
      if (mounted) setState(() => _error = e.message);
      return;
    }
    if (mounted) {
      ref.invalidate(crewmateTasksProvider((widget.device, widget.crewmateId)));
    }
  }

  Future<void> _startGithubLogin() async {
    setState(() => _error = null);
    try {
      final mux = await requireMuxOf(ref, widget.device);
      await _login.start(mux, _pollGithubLogin);
    } on DeviceUnavailable catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _pollGithubLogin() async {
    final mux = liveMux(ref, widget.device);
    if (mux == null) return;
    final (result, _) = await _login.pollOnce(mux);
    // Wake the runner once the user has authorized.
    if (result == GithubPoll.done && mounted) {
      await mux.call('crew_github_connect_resume', {});
    }
  }

  /// Primary + Cancel, the row every kind but `choose` ends with.
  Widget _buttons(String primary, VoidCallback? onPrimary, {String? cancel}) =>
      ActionButtons(
        primary: primary,
        onPrimary: onPrimary,
        cancel: cancel ?? context.l10n.common_action_cancel,
        onCancel: _submitting ? null : _cancel,
      );

  Widget? _endUser(TaskAction action, bool busy) {
    // A question to an end user of an app is read-only here (#1394).
    final forEndUser = widget.task.forEndUser;
    return forEndUser != null &&
            (action.kind == 'choose' || action.kind == 'input')
        ? EndUserAction(
            action: action,
            who: authorName(context.l10n, forEndUser, null),
            busy: busy,
            onCancel: _cancel,
          )
        : null;
  }

  @override
  Widget build(BuildContext context) {
    final action = widget.task.action;
    if (action == null) return const SizedBox.shrink();

    final busy = _submitting;
    final endUser = _endUser(action, busy);
    final cardContent =
        endUser ??
        switch (action.kind) {
          'connect_github' => ConnectGithubAction(
            action: action,
            flow: _login.flow,
            polling: _login.polling,
            onCancelFlow: _login.cancel,
            buttons: _buttons(
              context.l10n.mobile_crew_chat_action_connect,
              busy ? null : _startGithubLogin,
              cancel: context.l10n.mobile_crew_uncertain_cancel_task,
            ),
          ),
          'provide_secret' => _text(
            action,
            busy,
            title:
                action.label ??
                context.l10n.mobile_crew_chat_action_secret_title,
            reason: true,
            hint: context.l10n.mobile_crew_chat_action_secret_hint,
            obscure: true,
          ),
          'input' => _text(
            action,
            busy,
            title:
                action.label ??
                context.l10n.mobile_crew_chat_action_input_title,
            reason: true,
            hint: action.placeholder ?? '',
            submitOnEnter: true,
          ),
          'choose' => ChooseAction(
            action: action,
            busy: busy,
            onPick: _submit,
            onCancel: _cancel,
            voiceAnswer:
                ref.watch(crewVoiceProvider(widget.device)).value?.enabled ??
                    false
                ? (transcript, lang) => answerActionByVoice(
                    ref,
                    widget.device,
                    widget.crewmateId,
                    widget.task.id,
                    transcript,
                    lang,
                  )
                : null,
          ),
          'sign_in_engine' => SignInEngineAction(
            action: action,
            busy: busy,
            onSignIn: (engine) =>
                openEngineSignin(context, ref, widget.device, engine),
            buttons: _buttons(
              context.l10n.common_action_done,
              busy ? null : () => _submit('done'),
            ),
          ),
          'add_trigger' => AddTriggerAction(
            action: action,
            crewmateId: widget.crewmateId,
            busy: busy,
            onAdd: () => _submit('add'),
            onSkip: () => _submit('skip'),
          ),
          'refused' => _retry(
            busy,
            title: context.l10n.mobile_crew_chat_action_refused_title,
            reasons: action.reasons,
          ),
          'prove_ui' => _retry(
            busy,
            title: context.l10n.mobile_crew_chat_action_prove_ui_title,
            reasons: [if (action.reason != null) action.reason!],
          ),
          'uncertain_call' => Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                context.l10n.mobile_crew_uncertain_title,
                style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                  fontWeight: FontWeight.w600,
                  color: AtlasColors.of(context).text,
                ),
              ),
              const SizedBox(height: Space.sm),
              Text(
                context.l10n.mobile_crew_uncertain_body,
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.sm),
              for (final call in action.uncertainCalls)
                Padding(
                  padding: const EdgeInsets.only(bottom: 2),
                  child: Text(
                    call,
                    style: Theme.of(context).textTheme.bodySmall!.copyWith(
                      fontFamily: 'monospace',
                      color: AtlasColors.of(context).text,
                    ),
                  ),
                ),
              const SizedBox(height: Space.md),
              Wrap(
                spacing: Space.sm,
                runSpacing: Space.sm,
                children: [
                  WarnPillButton(
                    label: context.l10n.mobile_crew_uncertain_happened,
                    onPressed: busy ? null : () => _submit('happened'),
                  ),
                  OutlinePillButton(
                    label: context.l10n.mobile_crew_uncertain_not_happened,
                    onPressed: busy ? null : () => _submit('not_happened'),
                  ),
                  OutlinePillButton(
                    label: context.l10n.mobile_crew_uncertain_cancel_task,
                    onPressed: busy ? null : _cancel,
                  ),
                ],
              ),
            ],
          ),
          // A tool call is held and nothing runs: the answer goes through the held call (`agent_approve`), here the owner only reads it.
          'approval' => Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                context.l10n.mobile_crew_approval_card_title(
                  action.approvalTool,
                ),
                style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                  fontWeight: FontWeight.w600,
                  color: AtlasColors.of(context).text,
                ),
              ),
              const SizedBox(height: Space.sm),
              Text(
                context.l10n.mobile_crew_approval_card_body(
                  approvalExpiry(context, action.approvalExpiresAt),
                ),
                style: Theme.of(context).textTheme.bodySmall!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.md),
              OutlinePillButton(
                label: context.l10n.mobile_crew_uncertain_cancel_task,
                onPressed: busy ? null : _cancel,
              ),
            ],
          ),
          'unattended_engine' => _unattended(action, busy),
          'budget' => _budget(action, busy),
          'engine_limit' => _engineLimit(action, busy),
          'delegation' => _delegation(action, busy),
          // An automatic start was dropped: nothing to decide, the owner reads it and dismisses it.
          'dropped' => Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                context.l10n.mobile_crew_dropped_title,
                style: Theme.of(context).textTheme.titleSmall,
              ),
              const SizedBox(height: Space.xs),
              Text(
                context.l10n.mobile_crew_dropped_detail(
                  action.dropped,
                  action.cap,
                ),
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.sm),
              OutlinePillButton(
                label: context.l10n.mobile_crew_dropped_dismiss,
                onPressed: busy ? null : () => _submit('dismiss'),
              ),
            ],
          ),
          // A card a newer crew server added: nothing to answer here, the task can still be cancelled.
          _ => Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                context.l10n.mobile_crew_unknown_update,
                style: Theme.of(context).textTheme.bodyMedium!
                    .copyWith(color: AtlasColors.of(context).muted),
              ),
              const SizedBox(height: Space.sm),
              OutlinePillButton(
                label: context.l10n.mobile_crew_uncertain_cancel_task,
                onPressed: busy ? null : _cancel,
              ),
            ],
          ),
        };

    return CrewmateCardFrame(
      children: [
        cardContent,
        // What went wrong with the last tap (offline, refused): one line for every kind of card.
        if (_error != null) ...[
          const SizedBox(height: Space.sm),
          CardError(_error!),
        ],
      ],
    );
  }

  Widget _text(
    TaskAction action,
    bool busy, {
    required String title,
    bool reason = false,
    String? hint,
    bool obscure = false,
    bool submitOnEnter = false,
  }) => TextAction(
    title: title,
    reason: reason ? action : null,
    controller: _controller,
    hint: hint,
    obscure: obscure,
    onSubmitted: submitOnEnter
        ? (v) {
            if (v.trim().isNotEmpty) _submit(v.trim());
          }
        : null,
    buttons: _buttons(
      context.l10n.mobile_crew_chat_action_submit,
      busy ? null : _submitText,
    ),
  );

  /// Another crewmate asked this one to do something and the policy holds it: allow it or deny it. What it asked is the
  /// other agent's text, shown quoted.
  Widget _delegation(TaskAction action, bool busy) {
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final name =
        ref
            .watch(crewProvider(widget.device))
            .value
            ?.crewmates
            .where((b) => b.id == widget.crewmateId)
            .firstOrNull
            ?.name ??
        '';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(l.mobile_crew_delegation_card_title(action.fromName, name)),
        const SizedBox(height: Space.xs),
        Text(
          l.mobile_crew_delegation_card_hint,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: c.muted),
        ),
        const SizedBox(height: Space.sm),
        Container(
          decoration: BoxDecoration(
            border: Border(left: BorderSide(color: c.muted, width: 2)),
          ),
          padding: const EdgeInsets.only(left: Space.sm),
          child: SelectableText(
            action.objective,
            style: Theme.of(context).textTheme.bodyMedium,
          ),
        ),
        // The rest of what the recipient will read: the owner approves all of it, not only the objective.
        if (action.delegationContext.isNotEmpty ||
            action.delegationPaths.isNotEmpty)
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () => setState(() => _detailsOpen = !_detailsOpen),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: Space.xs),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      l.mobile_crew_delegation_details(
                        action.delegationContextChars,
                        action.delegationPaths.length,
                      ),
                      style: Theme.of(context).textTheme.bodySmall!
                          .copyWith(color: c.muted),
                    ),
                  ),
                  Icon(
                    _detailsOpen
                        ? Icons.expand_less_rounded
                        : Icons.expand_more_rounded,
                    color: c.faint,
                    size: 20,
                  ),
                ],
              ),
            ),
          ),
        if (_detailsOpen) ...[
          if (action.delegationContext.isNotEmpty)
            SelectableText(
              action.delegationContext,
              style: Theme.of(context).textTheme.bodyMedium,
            ),
          if (action.delegationContextChars >
              action.delegationContext.characters.length)
            Text(
              l.mobile_crew_delegation_cut(
                action.delegationContextChars -
                    action.delegationContext.characters.length,
              ),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: c.muted),
            ),
          for (final p in action.delegationPaths)
            SelectableText(
              p,
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(fontFamily: 'monospace'),
            ),
        ],
        const SizedBox(height: Space.md),
        Wrap(
          spacing: Space.sm,
          runSpacing: Space.sm,
          children: [
            WarnPillButton(
              label: l.mobile_crew_delegation_allow,
              onPressed: busy ? null : () => _submit('allow'),
            ),
            OutlinePillButton(
              label: l.mobile_crew_delegation_deny,
              onPressed: busy ? null : () => _submit('deny'),
            ),
          ],
        ),
      ],
    );
  }

  /// A daily limit is used up: raise it for today and the task goes on, or stop the task.
  Widget _budget(TaskAction action, bool busy) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toLanguageTag();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(budgetTitle(l, action.limit)),
        const SizedBox(height: Space.xs),
        Text(
          budgetDetail(l, locale, action),
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
        const SizedBox(height: Space.md),
        // Two labels that can be long in another language: they wrap to a second line instead of overflowing.
        Wrap(
          spacing: Space.sm,
          runSpacing: Space.sm,
          children: [
            WarnPillButton(
              label: l.mobile_crew_budget_raise,
              onPressed: busy ? null : () => _submit('raise'),
            ),
            OutlinePillButton(
              label: l.mobile_crew_budget_stop,
              onPressed: busy ? null : () => _submit('stop'),
            ),
          ],
        ),
      ],
    );
  }

  /// Every engine account the crewmate may use is at its plan limit (#1266): the task goes on by itself when the first is back
  /// (said with the time), or the owner tries the accounts now or stops it.
  Widget _engineLimit(TaskAction action, bool busy) {
    final l = context.l10n;
    final locale = Localizations.localeOf(context).toString();
    final engine = engineLabels[action.engine] ?? action.engine ?? '';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(l.mobile_crew_accounts_card_title),
        const SizedBox(height: Space.xs),
        Text(
          l.mobile_crew_accounts_card_detail(
            engine,
            accountTime(locale, action.limitUntil),
          ),
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
        for (final a in action.limitedAccounts)
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(
              l.mobile_crew_accounts_card_account_back(
                accountLabelName(l, a.name),
                accountTime(locale, a.until),
              ),
              style: Theme.of(context).textTheme.bodySmall!
                  .copyWith(color: AtlasColors.of(context).muted),
            ),
          ),
        const SizedBox(height: Space.md),
        Wrap(
          spacing: Space.sm,
          runSpacing: Space.sm,
          children: [
            WarnPillButton(
              key: const Key('accounts-retry'),
              label: l.mobile_crew_accounts_card_retry,
              onPressed: busy ? null : () => _submit('retry'),
            ),
            OutlinePillButton(
              key: const Key('accounts-stop'),
              label: l.mobile_crew_accounts_card_stop,
              onPressed: busy ? null : () => _submit('stop'),
            ),
          ],
        ),
      ],
    );
  }

  /// The task did not start: its engine cannot ask and it is not the owner's. Retry once the crew policy allows it.
  Widget _unattended(TaskAction action, bool busy) {
    final l = context.l10n;
    final engine = action.engine ?? '';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(l.mobile_crew_unattended_title(engine)),
        const SizedBox(height: Space.xs),
        Text(
          l.mobile_crew_unattended_hint(engine),
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
        const SizedBox(height: Space.md),
        _buttons(
          context.l10n.common_action_retry,
          busy ? null : () => _submit('retry'),
          cancel: context.l10n.mobile_crew_uncertain_cancel_task,
        ),
      ],
    );
  }

  Widget _retry(
    bool busy, {
    required String title,
    required List<String> reasons,
  }) => RetryAction(
    title: title,
    reasons: reasons,
    task: widget.task,
    device: widget.device,
    crewmateId: widget.crewmateId,
    images: _images,
    busy: busy,
    onRemoveImage: (i) => setState(() => _images.removeAt(i)),
    onAddImage: _addImages,
    onRetry: () => _submit('retry'),
    onOverride: () => _submit('override'),
  );
}
