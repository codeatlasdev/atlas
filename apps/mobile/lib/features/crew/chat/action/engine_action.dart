import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_ops_models.dart';
import 'package:atlas_mobile/core/protocol/crew_task.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/chat/action/action_parts.dart';
import 'package:atlas_mobile/features/crew/widgets/pill_buttons.dart';

/// `sign_in_engine`: the engine's sign-in is opened from here ([onSignIn]) when hostd can
/// run it; the card's [buttons] (Done) say it is finished.
class SignInEngineAction extends StatelessWidget {
  const SignInEngineAction({
    super.key,
    required this.action,
    required this.busy,
    required this.onSignIn,
    required this.buttons,
  });

  final TaskAction action;
  final bool busy;
  final void Function(String engine) onSignIn;
  final Widget buttons;

  @override
  Widget build(BuildContext context) {
    final engine = action.engine ?? 'engine';
    // Only the engines hostd can sign in get the button; any other name keeps the Settings text.
    final canSignInHere = engineLabels.containsKey(engine);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ActionTitle(
          context.l10n.mobile_crew_chat_engine_sign_in_title(
            engineLabels[engine] ?? engine,
          ),
        ),
        const SizedBox(height: Space.xs),
        Text(
          canSignInHere
              ? context.l10n.mobile_crew_chat_engine_sign_in_here_hint
              : context.l10n.mobile_crew_chat_engine_sign_in_other_hint(engine),
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: AtlasColors.of(context).muted),
        ),
        const SizedBox(height: Space.md),
        if (canSignInHere) ...[
          WarnPillButton(
            key: const Key('sign-in-here'),
            label: context.l10n.mobile_crew_chat_engine_sign_in_here,
            onPressed: busy ? null : () => onSignIn(engine),
          ),
          const SizedBox(height: Space.sm),
        ],
        buttons,
      ],
    );
  }
}
