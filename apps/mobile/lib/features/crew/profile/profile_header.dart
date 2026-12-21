/// The top of a crewmate's profile: portrait, name, job tag and its state / engine / server chips.
library;

import 'package:material_ui/material_ui.dart';

import 'package:atlas_mobile/core/protocol/crew_models.dart';
import 'package:atlas_mobile/core/ui/agent_logo.dart';
import 'package:atlas_mobile/core/ui/atlas_theme.dart';
import 'package:atlas_mobile/core/ui/components.dart';
import 'package:atlas_mobile/core/ui/l10n.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_avatar.dart';
import 'package:atlas_mobile/features/crew/avatar/crewmate_look.dart';
import 'package:atlas_mobile/features/crew/crew_status.dart';
import 'package:atlas_mobile/features/crew/crew_text.dart';

class ProfileHeader extends StatelessWidget {
  const ProfileHeader({
    super.key,
    required this.crewmate,
    required this.hostName,
    required this.state,
  });
  final CrewmateEntry crewmate;
  final String hostName;
  final CrewState state;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final tag = crewRoleTag(crewmate.role);
    final color = state.color(c);
    final stateWord = state.wordIn(context.l10n);
    final word = stateWord[0].toUpperCase() + stateWord.substring(1);
    return Column(
      children: [
        Crewmate(
          seed: crewmate.id,
          look: crewmate.look,
          state: state,
          size: 150,
        ),
        const SizedBox(height: Space.sm),
        Text(
          crewmate.name,
          style: Theme.of(context).textTheme.headlineMedium!
              .copyWith(fontWeight: FontWeight.w700, color: c.text),
          textAlign: TextAlign.center,
        ),
        if (tag.isNotEmpty) ...[
          const SizedBox(height: 2),
          Text(
            tag,
            style: Theme.of(context).textTheme.bodyLarge!
                .copyWith(color: c.muted),
          ),
        ],
        const SizedBox(height: Space.md),
        Wrap(
          alignment: WrapAlignment.center,
          spacing: 8,
          runSpacing: 8,
          children: [
            ProfileChip(
              dot: color,
              label: word,
              color: color,
              pulse: state.pulses,
            ),
            if (crewmate.statusLabel(context.l10n) case final status?)
              ProfileChip(
                icon: crewmate.isArchived
                    ? Icons.inventory_2_outlined
                    : Icons.pause_circle_outline_rounded,
                label: status,
                color: crewmate.isArchived ? c.muted : c.warning,
              ),
            ProfileChip(
              label: crewmate.agent,
              child: AgentLogo(crewmate.agent, size: 14),
            ),
            ProfileChip(icon: Icons.dns_outlined, label: hostName),
          ],
        ),
      ],
    );
  }
}

class ProfileChip extends StatelessWidget {
  const ProfileChip({
    super.key,
    required this.label,
    this.icon,
    this.child,
    this.dot,
    this.color,
    this.pulse = false,
  });
  final String label;
  final IconData? icon;
  final Widget? child;
  final Color? dot;
  final Color? color;
  final bool pulse;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: Space.md,
        vertical: Space.sm,
      ),
      decoration: BoxDecoration(
        color: (color ?? c.text).withValues(alpha: .08),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (dot != null) StatusDot(color: dot!, size: 6, pulse: pulse),
          if (icon != null) ...[
            Icon(icon, size: 14, color: c.muted),
            const SizedBox(width: Space.sm),
          ],
          if (child != null) ...[child!, const SizedBox(width: Space.sm)],
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 180),
            child: Text(
              label,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodyMedium!.copyWith(
                fontWeight: FontWeight.w600,
                color: color ?? c.muted,
              ),
            ),
          ),
        ],
      ),
    );
  }
}
