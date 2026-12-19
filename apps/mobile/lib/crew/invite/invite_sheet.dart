/// The invite sheet (#1313): the owner picks a role and gets a link. This file is the Invites change's; the People screen only
/// opens it with the crew server (a [MacDevice], what every call of the phone goes through).
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/models.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';

Future<void> showInviteSheet(
  BuildContext context, {
  required MacDevice device,
}) => showModalBottomSheet<void>(
  context: context,
  builder: (_) => SafeArea(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Text(context.l10n.mobile_crew_people_invite_action),
    ),
  ),
);
