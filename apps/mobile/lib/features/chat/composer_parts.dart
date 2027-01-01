part of 'composer.dart';

/// One round button of the composer's row, 48 to the finger.
class _BarButton extends StatelessWidget {
  const _BarButton({
    required this.icon,
    required this.label,
    required this.onTap,
    this.tip,
    this.filled = false,
  });
  final IconData icon;
  final String label;
  final String? tip;
  final VoidCallback? onTap;
  final bool filled;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return Tooltip(
      message: tip ?? label,
      child: Semantics(
        button: true,
        enabled: onTap != null,
        label: label,
        child: Pressable(
          onTap: onTap,
          child: Opacity(
            opacity: onTap == null ? .4 : 1,
            child: SizedBox.square(
              dimension: 48,
              child: Center(
                child: Container(
                  width: 38,
                  height: 38,
                  alignment: Alignment.center,
                  decoration: filled
                      ? BoxDecoration(color: c.accent, shape: BoxShape.circle)
                      : null,
                  child: Icon(
                    icon,
                    size: 22,
                    color: filled ? c.onAccent : c.text,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The chip above the field that makes the next message read-only: a switch, announced as one.
class _ReadOnlySwitch extends StatelessWidget {
  const _ReadOnlySwitch({required this.on, required this.onChanged});
  final bool on;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    final l = context.l10n;
    return Semantics(
      toggled: on,
      hint: l.mobile_crew_chat_read_only_tip,
      label: l.mobile_crew_chat_read_only,
      excludeSemantics: true,
      child: FilterChip(
        key: const ValueKey('read-only-switch'),
        avatar: Icon(
          Icons.visibility_outlined,
          size: 16,
          color: on ? c.onAccent : c.muted,
        ),
        label: Text(
          l.mobile_crew_chat_read_only,
          style: Theme.of(context).textTheme.bodySmall!
              .copyWith(color: on ? c.onAccent : c.muted),
        ),
        selected: on,
        showCheckmark: false,
        selectedColor: c.accent,
        onSelected: onChanged,
        materialTapTargetSize: MaterialTapTargetSize.padded,
      ),
    );
  }
}

/// One attachment above the field: a picture or a file's name, with a remove button.
class _PendingThumb extends StatelessWidget {
  const _PendingThumb({
    super.key,
    required this.file,
    required this.onRemove,
    this.note,
  });
  final Attachment file;
  final String? note;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final c = AtlasColors.of(context);
    return SizedBox(
      width: file.image && note == null ? 64 : 160,
      child: Stack(
        children: [
          if (file.image && note == null)
            ClipRRect(
              borderRadius: BorderRadius.circular(12),
              child: Image.memory(
                file.bytes,
                width: 64,
                height: 64,
                cacheWidth: 192,
                fit: BoxFit.cover,
                // A truncated file passes the signature check; it must not break the composer.
                errorBuilder: (_, _, _) => Container(
                  width: 64,
                  height: 64,
                  color: c.overlay,
                  child: Icon(Icons.broken_image_outlined, color: c.faint),
                ),
              ),
            )
          else
            Container(
              padding: const EdgeInsets.fromLTRB(Space.sm, Space.sm, 28, 0),
              alignment: Alignment.topLeft,
              decoration: BoxDecoration(
                color: c.overlay,
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: c.border),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    file.name,
                    maxLines: note == null ? 2 : 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                  if (note != null)
                    Flexible(
                      child: Text(
                        note!,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: Theme.of(context).textTheme.labelSmall!
                            .copyWith(color: c.muted),
                      ),
                    ),
                ],
              ),
            ),
          // Inside the thumbnail, never poking out of the list: a badge half outside its slot lost half its
          // taps. A 32 px target around the 24 px dot.
          Positioned(
            top: 0,
            right: 0,
            child: Semantics(
              container: true,
              button: true,
              label: context.l10n.mobile_crew_chat_remove_image(file.name),
              child: Pressable(
                onTap: onRemove,
                child: SizedBox.square(
                  dimension: 32,
                  child: Center(
                    child: Container(
                      width: 24,
                      height: 24,
                      decoration: BoxDecoration(
                        color: c.overlay,
                        shape: BoxShape.circle,
                        border: Border.all(color: c.border),
                      ),
                      child: Icon(Icons.close_rounded, size: 14, color: c.text),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
