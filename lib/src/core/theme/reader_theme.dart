import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

enum VellumThemeId { paper, sepia, dark, oled }

enum PageTurnMode { slide, instant, scroll }

@immutable
class VellumThemePalette {
  final VellumThemeId id;
  final String label;
  final Color background;
  final Color foreground;
  final Color mutedForeground;
  final Color hudSurface;
  final Color accent;
  final Color footnotePill;
  final Brightness brightness;

  const VellumThemePalette({
    required this.id,
    required this.label,
    required this.background,
    required this.foreground,
    required this.mutedForeground,
    required this.hudSurface,
    required this.accent,
    required this.footnotePill,
    required this.brightness,
  });

  bool get isDark => brightness == Brightness.dark;

  static const paper = VellumThemePalette(
    id: VellumThemeId.paper,
    label: 'Paper',
    background: Color(0xFFFAF9F6),
    foreground: Color(0xFF1C1B18),
    mutedForeground: Color(0xFF6B675E),
    hudSurface: Color(0xF2F3F0EA),
    accent: Color(0xFFB45309),
    footnotePill: Color(0xFFE7E2D8),
    brightness: Brightness.light,
  );

  static const sepia = VellumThemePalette(
    id: VellumThemeId.sepia,
    label: 'Sepia',
    background: Color(0xFFF4ECD8),
    foreground: Color(0xFF33291E),
    mutedForeground: Color(0xFF7A6A56),
    hudSurface: Color(0xF2EAE0C8),
    accent: Color(0xFF9A3412),
    footnotePill: Color(0xFFE2D5BA),
    brightness: Brightness.light,
  );

  static const dark = VellumThemePalette(
    id: VellumThemeId.dark,
    label: 'Dark',
    background: Color(0xFF1A1B1E),
    foreground: Color(0xFFDADCE0),
    mutedForeground: Color(0xFF8E929B),
    hudSurface: Color(0xF225272C),
    accent: Color(0xFFF59E0B),
    footnotePill: Color(0xFF2E3138),
    brightness: Brightness.dark,
  );

  static const oled = VellumThemePalette(
    id: VellumThemeId.oled,
    label: 'OLED',
    background: Color(0xFF000000),
    foreground: Color(0xFFCFCFCF),
    mutedForeground: Color(0xFF787878),
    hudSurface: Color(0xF2121214),
    accent: Color(0xFFF59E0B),
    footnotePill: Color(0xFF1E1E22),
    brightness: Brightness.dark,
  );

  static VellumThemePalette fromId(VellumThemeId id) => switch (id) {
        VellumThemeId.paper => paper,
        VellumThemeId.sepia => sepia,
        VellumThemeId.dark => dark,
        VellumThemeId.oled => oled,
      };
}

@immutable
class TypographySettings {
  final VellumThemeId themeId;
  final String fontFamily;
  final double fontSize;
  final double lineHeight;
  final double paragraphSpacing;
  final double horizontalMargin;
  final TextAlign textAlign;
  final bool hyphenationEnabled;
  final PageTurnMode turnMode;

  const TypographySettings({
    this.themeId = VellumThemeId.sepia,
    this.fontFamily = 'Literata',
    this.fontSize = 18.0,
    this.lineHeight = 1.50,
    this.paragraphSpacing = 12.0,
    this.horizontalMargin = 22.0,
    this.textAlign = TextAlign.justify,
    this.hyphenationEnabled = true,
    this.turnMode = PageTurnMode.slide,
  });

  VellumThemePalette get palette => VellumThemePalette.fromId(themeId);

  TypographySettings copyWith({
    VellumThemeId? themeId,
    String? fontFamily,
    double? fontSize,
    double? lineHeight,
    double? paragraphSpacing,
    double? horizontalMargin,
    TextAlign? textAlign,
    bool? hyphenationEnabled,
    PageTurnMode? turnMode,
  }) {
    return TypographySettings(
      themeId: themeId ?? this.themeId,
      fontFamily: fontFamily ?? this.fontFamily,
      fontSize: fontSize ?? this.fontSize,
      lineHeight: lineHeight ?? this.lineHeight,
      paragraphSpacing: paragraphSpacing ?? this.paragraphSpacing,
      horizontalMargin: horizontalMargin ?? this.horizontalMargin,
      textAlign: textAlign ?? this.textAlign,
      hyphenationEnabled: hyphenationEnabled ?? this.hyphenationEnabled,
      turnMode: turnMode ?? this.turnMode,
    );
  }

  bool requiresRepagination(TypographySettings other) =>
      fontFamily != other.fontFamily ||
      fontSize != other.fontSize ||
      lineHeight != other.lineHeight ||
      paragraphSpacing != other.paragraphSpacing ||
      horizontalMargin != other.horizontalMargin ||
      textAlign != other.textAlign ||
      hyphenationEnabled != other.hyphenationEnabled;
}

class TypographyNotifier extends Notifier<TypographySettings> {
  @override
  TypographySettings build() => const TypographySettings();

  void update(TypographySettings next) => state = next;
  void setTheme(VellumThemeId id) => state = state.copyWith(themeId: id);
  void setFontFamily(String family) => state = state.copyWith(fontFamily: family);
  void setTurnMode(PageTurnMode mode) => state = state.copyWith(turnMode: mode);
  void setTextAlign(TextAlign align) => state = state.copyWith(textAlign: align);
}

final typographyProvider =
    NotifierProvider<TypographyNotifier, TypographySettings>(TypographyNotifier.new);
