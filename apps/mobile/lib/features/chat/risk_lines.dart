import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/command_risk.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

/// What the command of a held call cannot take back or reaches outside, one line each; nothing when it finds nothing.
class RiskLines extends StatelessWidget {
  const RiskLines(this.input, {super.key});

  /// The input of the call.
  final Object? input;

  @override
  Widget build(BuildContext context) {
    final command = input is Map ? (input as Map)['command'] : null;
    if (command is! String) return const SizedBox.shrink();
    final l = context.l10n;
    final c = AtlasColors.of(context);
    final style = Theme.of(context).textTheme.bodySmall!
        .copyWith(color: c.error, fontWeight: FontWeight.w600);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final risk in risksOf(command))
          Padding(
            padding: const EdgeInsets.only(top: Space.xs),
            child: Text(switch (risk) {
              Risk.force => l.mobile_chat_risk_force,
              Risk.delete => l.mobile_chat_risk_delete,
              Risk.discard => l.mobile_chat_risk_discard,
              Risk.download => l.mobile_chat_risk_download,
              Risk.admin => l.mobile_chat_risk_admin,
              Risk.push => l.mobile_chat_risk_push,
            }, style: style),
          ),
      ],
    );
  }
}
