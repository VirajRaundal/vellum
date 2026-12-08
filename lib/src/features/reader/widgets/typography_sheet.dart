import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';

class VellumTypographySheet extends StatefulWidget {
  final TypographySettings initialSettings;
  final VoidCallback? onDragStart;
  final ValueChanged<TypographySettings> onLiveChanged;
  final ValueChanged<TypographySettings> onCommitted;

  const VellumTypographySheet({
    super.key,
    required this.initialSettings,
    this.onDragStart,
    required this.onLiveChanged,
    required this.onCommitted,
  });

  @override
  State<VellumTypographySheet> createState() => _VellumTypographySheetState();
}

class _VellumTypographySheetState extends State<VellumTypographySheet> {
  static const List<String> _fontFamilies = [
    'Literata',
    'Inter',
    'JetBrainsMono',
  ];

  late TypographySettings _draft;

  @override
  void initState() {
    super.initState();
    _draft = widget.initialSettings;
  }

  @override
  void didUpdateWidget(covariant VellumTypographySheet oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialSettings != widget.initialSettings) {
      _draft = widget.initialSettings;
    }
  }

  void _applyImmediate(TypographySettings next) {
    setState(() => _draft = next);
    widget.onLiveChanged(next);
    widget.onCommitted(next);
  }

  @override
  Widget build(BuildContext context) {
    final palette = _draft.palette;

    return Container(
      decoration: BoxDecoration(
        color: palette.hudSurface,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(24)),
        boxShadow: [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.22),
            blurRadius: 24,
            offset: const Offset(0, -4),
          ),
        ],
      ),
      child: SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(20, 12, 20, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Center(
                child: Container(
                  width: 38,
                  height: 4,
                  decoration: BoxDecoration(
                    color: palette.mutedForeground.withValues(alpha: 0.35),
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
              ),
              const SizedBox(height: 16),

              // 4 Theme Swatches: Paper, Sepia, Dark, OLED
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  for (final id in VellumThemeId.values)
                    Expanded(
                      child: _ThemeSwatchButton(
                        palette: VellumThemePalette.fromId(id),
                        selected: _draft.themeId == id,
                        activeAccent: palette.accent,
                        labelColor: palette.foreground,
                        onTap: () =>
                            _applyImmediate(_draft.copyWith(themeId: id)),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 16),

              // Font family chips
              Row(
                children: [
                  for (final family in _fontFamilies) ...[
                    Expanded(
                      child: ChoiceChip(
                        key: ValueKey('font_chip_$family'),
                        label: Center(
                          child: Text(
                            family == 'JetBrainsMono' ? 'Mono' : family,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: family,
                              fontSize: 13,
                              fontWeight: FontWeight.w600,
                              color: _draft.fontFamily == family
                                  ? palette.accent
                                  : palette.foreground,
                            ),
                          ),
                        ),
                        selected: _draft.fontFamily == family,
                        showCheckmark: false,
                        backgroundColor:
                            palette.background.withValues(alpha: 0.55),
                        selectedColor: palette.accent.withValues(alpha: 0.16),
                        side: BorderSide(
                          color: _draft.fontFamily == family
                              ? palette.accent
                              : palette.mutedForeground.withValues(alpha: 0.25),
                        ),
                        onSelected: (_) => _applyImmediate(
                          _draft.copyWith(fontFamily: family),
                        ),
                      ),
                    ),
                    if (family != _fontFamilies.last) const SizedBox(width: 8),
                  ],
                ],
              ),
              const SizedBox(height: 14),

              // Sliders: Font Size, Line Height, Margins
              _SliderRow(
                sliderKey: const ValueKey('slider_font_size'),
                label: 'Font Size',
                valueText: '${_draft.fontSize.round()} pt',
                value: _draft.fontSize.clamp(12.0, 34.0),
                min: 12.0,
                max: 34.0,
                divisions: 22,
                palette: palette,
                onChangeStart: (_) => widget.onDragStart?.call(),
                onChanged: (v) {
                  final next = _draft.copyWith(fontSize: v.roundToDouble());
                  setState(() => _draft = next);
                  widget.onLiveChanged(next);
                },
                onChangeEnd: (v) {
                  final next = _draft.copyWith(fontSize: v.roundToDouble());
                  setState(() => _draft = next);
                  widget.onCommitted(next);
                },
              ),
              _SliderRow(
                sliderKey: const ValueKey('slider_line_height'),
                label: 'Line Height',
                valueText: '${_draft.lineHeight.toStringAsFixed(2)}x',
                value: _draft.lineHeight.clamp(1.15, 2.05),
                min: 1.15,
                max: 2.05,
                divisions: 18,
                palette: palette,
                onChangeStart: (_) => widget.onDragStart?.call(),
                onChanged: (v) {
                  final rounded = (v * 20).round() / 20.0;
                  final next = _draft.copyWith(lineHeight: rounded);
                  setState(() => _draft = next);
                  widget.onLiveChanged(next);
                },
                onChangeEnd: (v) {
                  final rounded = (v * 20).round() / 20.0;
                  final next = _draft.copyWith(lineHeight: rounded);
                  setState(() => _draft = next);
                  widget.onCommitted(next);
                },
              ),
              _SliderRow(
                sliderKey: const ValueKey('slider_margins'),
                label: 'Margins',
                valueText: '${_draft.horizontalMargin.round()} px',
                value: _draft.horizontalMargin.clamp(12.0, 44.0),
                min: 12.0,
                max: 44.0,
                divisions: 16,
                palette: palette,
                onChangeStart: (_) => widget.onDragStart?.call(),
                onChanged: (v) {
                  final next =
                      _draft.copyWith(horizontalMargin: v.roundToDouble());
                  setState(() => _draft = next);
                  widget.onLiveChanged(next);
                },
                onChangeEnd: (v) {
                  final next =
                      _draft.copyWith(horizontalMargin: v.roundToDouble());
                  setState(() => _draft = next);
                  widget.onCommitted(next);
                },
              ),
              const SizedBox(height: 12),

              // Alignment & Page Turn toggles
              Row(
                children: [
                  Expanded(
                    child: SegmentedButton<TextAlign>(
                      key: const ValueKey('toggle_text_align'),
                      showSelectedIcon: false,
                      segments: const [
                        ButtonSegment(
                          value: TextAlign.left,
                          label: Text('Left'),
                        ),
                        ButtonSegment(
                          value: TextAlign.justify,
                          label: Text('Justify'),
                        ),
                      ],
                      selected: {
                        _draft.textAlign == TextAlign.left
                            ? TextAlign.left
                            : TextAlign.justify,
                      },
                      onSelectionChanged: (sel) => _applyImmediate(
                        _draft.copyWith(textAlign: sel.first),
                      ),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: SegmentedButton<PageTurnMode>(
                      key: const ValueKey('toggle_turn_mode'),
                      showSelectedIcon: false,
                      segments: const [
                        ButtonSegment(
                          value: PageTurnMode.slide,
                          label: Text('Slide'),
                        ),
                        ButtonSegment(
                          value: PageTurnMode.instant,
                          label: Text('Instant'),
                        ),
                      ],
                      selected: {
                        _draft.turnMode == PageTurnMode.instant
                            ? PageTurnMode.instant
                            : PageTurnMode.slide,
                      },
                      onSelectionChanged: (sel) => _applyImmediate(
                        _draft.copyWith(turnMode: sel.first),
                      ),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ThemeSwatchButton extends StatelessWidget {
  final VellumThemePalette palette;
  final bool selected;
  final Color activeAccent;
  final Color labelColor;
  final VoidCallback onTap;

  const _ThemeSwatchButton({
    required this.palette,
    required this.selected,
    required this.activeAccent,
    required this.labelColor,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      key: ValueKey('theme_swatch_${palette.id.name}'),
      onTap: onTap,
      behavior: HitTestBehavior.opaque,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: 52,
            height: 40,
            decoration: BoxDecoration(
              color: palette.background,
              borderRadius: BorderRadius.circular(12),
              border: Border.all(
                color: selected
                    ? activeAccent
                    : palette.mutedForeground.withValues(alpha: 0.35),
                width: selected ? 2.5 : 1.0,
              ),
            ),
            alignment: Alignment.center,
            child: Text(
              'Aa',
              style: TextStyle(
                color: palette.foreground,
                fontSize: 16,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          const SizedBox(height: 5),
          Text(
            palette.label,
            style: TextStyle(
              fontSize: 11,
              fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
              color: selected ? activeAccent : labelColor,
            ),
          ),
        ],
      ),
    );
  }
}

class _SliderRow extends StatelessWidget {
  final Key sliderKey;
  final String label;
  final String valueText;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final VellumThemePalette palette;
  final ValueChanged<double>? onChangeStart;
  final ValueChanged<double> onChanged;
  final ValueChanged<double> onChangeEnd;

  const _SliderRow({
    required this.sliderKey,
    required this.label,
    required this.valueText,
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.palette,
    this.onChangeStart,
    required this.onChanged,
    required this.onChangeEnd,
  });

  @override
  Widget build(BuildContext context) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            Text(
              label,
              style: TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w600,
                color: palette.foreground,
              ),
            ),
            Text(
              valueText,
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w600,
                color: palette.mutedForeground,
              ),
            ),
          ],
        ),
        SliderTheme(
          data: SliderTheme.of(context).copyWith(
            activeTrackColor: palette.accent,
            thumbColor: palette.accent,
            inactiveTrackColor: palette.mutedForeground.withValues(alpha: 0.25),
            overlayColor: palette.accent.withValues(alpha: 0.14),
            trackHeight: 3.0,
          ),
          child: Slider(
            key: sliderKey,
            value: value,
            min: min,
            max: max,
            divisions: divisions,
            onChangeStart: onChangeStart,
            onChanged: onChanged,
            onChangeEnd: onChangeEnd,
          ),
        ),
      ],
    );
  }
}
