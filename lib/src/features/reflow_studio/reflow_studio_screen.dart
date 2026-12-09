import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:vellum/src/core/theme/reader_theme.dart';
import 'package:vellum/src/features/reflow_studio/models/reflow_config_dto.dart';
import 'package:vellum/src/features/reflow_studio/widgets/pdf_margin_crop_canvas.dart';
import 'package:vellum/src/rust/api/engine.dart' as rust_engine;

@immutable
class ReflowStudioResult {
  final int newRevision;
  final int elapsedMs;

  const ReflowStudioResult({
    required this.newRevision,
    required this.elapsedMs,
  });
}

class ReflowStudioScreen extends StatefulWidget {
  final String bookId;
  final String booksRootDir;
  final String pdfPath;
  final int totalSourcePages;
  final ReflowConfigDto initialConfig;
  final VellumThemePalette palette;

  const ReflowStudioScreen({
    super.key,
    required this.bookId,
    required this.booksRootDir,
    required this.pdfPath,
    required this.totalSourcePages,
    required this.initialConfig,
    required this.palette,
  });

  @override
  State<ReflowStudioScreen> createState() => _ReflowStudioScreenState();
}

class _ReflowStudioScreenState extends State<ReflowStudioScreen> {
  late ReflowConfigDto _draft;
  int _previewPageIndex = 0;
  late bool _nightInvert;
  bool _recompiling = false;

  @override
  void initState() {
    super.initState();
    _draft = widget.initialConfig;
    _nightInvert = widget.palette.isDark;
  }

  void _stepPage(int delta) {
    final maxPage = math.max(0, widget.totalSourcePages - 1);
    setState(() {
      _previewPageIndex = (_previewPageIndex + delta).clamp(0, maxPage);
    });
  }

  Future<void> _applyAndRecompile() async {
    if (_recompiling) return;
    setState(() => _recompiling = true);
    final sw = Stopwatch()..start();
    try {
      final newRev = await rust_engine.recompileBookReflow(
        bookId: widget.bookId,
        booksRootDir: widget.booksRootDir,
        reflowConfigJson: _draft.toRustJsonString(),
      );
      sw.stop();
      if (!mounted) return;
      Navigator.of(context).pop(
        ReflowStudioResult(
          newRevision: newRev,
          elapsedMs: sw.elapsedMilliseconds,
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _recompiling = false);
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Reflow failed: $e')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final palette = widget.palette;
    final parityLabel = _previewPageIndex % 2 == 0 ? 'Even' : 'Odd';

    return Scaffold(
      backgroundColor: palette.background,
      appBar: AppBar(
        backgroundColor: palette.hudSurface,
        foregroundColor: palette.foreground,
        title: const Text('Reflow Studio'),
        actions: [
          IconButton(
            tooltip: 'Night Invert',
            icon: Icon(
              _nightInvert ? Icons.light_mode_rounded : Icons.dark_mode_rounded,
              color: palette.accent,
            ),
            onPressed: () => setState(() => _nightInvert = !_nightInvert),
          ),
        ],
      ),
      body: Column(
        children: [
          // Interactive crop canvas + page stepper
          Container(
            height: 280,
            color: Colors.black.withValues(alpha: 0.14),
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 6),
            child: PdfMarginCropCanvas(
              pdfPath: widget.pdfPath,
              pageIndex: _previewPageIndex,
              cropRect: _draft.cropRect,
              nightInvert: _nightInvert,
              palette: palette,
              onCropChanged: (rect) =>
                  setState(() => _draft = _draft.copyWith(cropRect: rect)),
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(6, 4, 10, 4),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      padding: EdgeInsets.zero,
                      constraints:
                          const BoxConstraints(minWidth: 32, minHeight: 36),
                      onPressed:
                          _previewPageIndex > 0 ? () => _stepPage(-1) : null,
                      icon: const Icon(Icons.chevron_left_rounded),
                    ),
                    Text(
                      'Page ${_previewPageIndex + 1} ($parityLabel)',
                      style: TextStyle(
                        color: palette.foreground,
                        fontWeight: FontWeight.w600,
                        fontSize: 12.5,
                      ),
                    ),
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      padding: EdgeInsets.zero,
                      constraints:
                          const BoxConstraints(minWidth: 32, minHeight: 36),
                      onPressed:
                          _previewPageIndex + 1 < widget.totalSourcePages
                              ? () => _stepPage(1)
                              : null,
                      icon: const Icon(Icons.chevron_right_rounded),
                    ),
                  ],
                ),
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    ActionChip(
                      key: const ValueKey('reflow_trim_8_chip'),
                      visualDensity: VisualDensity.compact,
                      padding: const EdgeInsets.symmetric(horizontal: 6),
                      label: const Text(
                        'Trim 8% Edges',
                        style: TextStyle(fontSize: 12),
                      ),
                      onPressed: () => setState(
                        () => _draft = _draft.copyWith(
                          cropRect: ReflowCropRect.trim8Percent,
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    TextButton(
                      style: TextButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 6),
                        minimumSize: const Size(40, 36),
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                      onPressed: () => setState(
                        () => _draft =
                            _draft.copyWith(cropRect: ReflowCropRect.fullPage),
                      ),
                      child: const Text('Reset'),
                    ),
                  ],
                ),
              ],
            ),
          ),

          Expanded(
            child: ListView(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
              children: [
                Text(
                  'LAYOUT PROFILE',
                  style: TextStyle(
                    color: palette.mutedForeground,
                    fontSize: 11,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.8,
                  ),
                ),
                const SizedBox(height: 8),
                GridView.count(
                  shrinkWrap: true,
                  physics: const NeverScrollableScrollPhysics(),
                  crossAxisCount: 2,
                  childAspectRatio: 2.35,
                  mainAxisSpacing: 8,
                  crossAxisSpacing: 8,
                  children: [
                    for (final prof in ReflowLayoutProfile.values)
                      InkWell(
                        key: ValueKey('profile_${prof.name}'),
                        borderRadius: BorderRadius.circular(12),
                        onTap: () => setState(
                          () => _draft = _draft.applyProfilePreset(prof),
                        ),
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 12,
                            vertical: 8,
                          ),
                          decoration: BoxDecoration(
                            color: _draft.profile == prof
                                ? palette.accent.withValues(alpha: 0.16)
                                : palette.hudSurface,
                            borderRadius: BorderRadius.circular(12),
                            border: Border.all(
                              color: _draft.profile == prof
                                  ? palette.accent
                                  : palette.mutedForeground
                                      .withValues(alpha: 0.22),
                              width: _draft.profile == prof ? 1.8 : 1.0,
                            ),
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            mainAxisAlignment: MainAxisAlignment.center,
                            children: [
                              Text(
                                prof.label,
                                style: TextStyle(
                                  color: palette.foreground,
                                  fontWeight: FontWeight.w700,
                                  fontSize: 13,
                                ),
                              ),
                              Text(
                                prof.subtitle,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: palette.mutedForeground,
                                  fontSize: 11,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: 16),

                SwitchListTile(
                  title: Text(
                    'Strip Running Headers & Footers',
                    style: TextStyle(color: palette.foreground, fontSize: 14),
                  ),
                  value: _draft.stripHeadersFooters,
                  activeThumbColor: palette.accent,
                  onChanged: (v) => setState(
                    () => _draft = _draft.copyWith(stripHeadersFooters: v),
                  ),
                ),
                SwitchListTile(
                  title: Text(
                    'Offline FST Dehyphenation',
                    style: TextStyle(color: palette.foreground, fontSize: 14),
                  ),
                  value: _draft.dehyphenate,
                  activeThumbColor: palette.accent,
                  onChanged: (v) =>
                      setState(() => _draft = _draft.copyWith(dehyphenate: v)),
                ),
                SwitchListTile(
                  title: Text(
                    'Extract Tables, Figures & Equations',
                    style: TextStyle(color: palette.foreground, fontSize: 14),
                  ),
                  value: _draft.extractHybridFigures,
                  activeThumbColor: palette.accent,
                  onChanged: (v) => setState(
                    () => _draft = _draft.copyWith(extractHybridFigures: v),
                  ),
                ),
                SwitchListTile(
                  title: Text(
                    'Detect Academic Footnotes',
                    style: TextStyle(color: palette.foreground, fontSize: 14),
                  ),
                  value: _draft.detectFootnotes,
                  activeThumbColor: palette.accent,
                  onChanged: (v) => setState(
                    () => _draft = _draft.copyWith(detectFootnotes: v),
                  ),
                ),

                const SizedBox(height: 8),
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    Text(
                      'Paragraph Split Sensitivity',
                      style: TextStyle(
                        color: palette.foreground,
                        fontWeight: FontWeight.w600,
                        fontSize: 13.5,
                      ),
                    ),
                    Text(
                      '${_draft.paragraphGapMultiplier.toStringAsFixed(2)}x',
                      style: TextStyle(
                        color: palette.mutedForeground,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
                Slider(
                  key: const ValueKey('reflow_gap_slider'),
                  value: _draft.paragraphGapMultiplier.clamp(1.10, 1.80),
                  min: 1.10,
                  max: 1.80,
                  divisions: 14,
                  activeColor: palette.accent,
                  onChanged: (v) => setState(
                    () => _draft = _draft.copyWith(paragraphGapMultiplier: v),
                  ),
                ),
              ],
            ),
          ),

          // Sticky bottom Apply button
          SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 14),
              child: SizedBox(
                width: double.infinity,
                height: 48,
                child: FilledButton(
                  key: const ValueKey('apply_reflow_btn'),
                  style: FilledButton.styleFrom(
                    backgroundColor: palette.accent,
                    foregroundColor: Colors.white,
                  ),
                  onPressed: _recompiling ? null : _applyAndRecompile,
                  child: _recompiling
                      ? const SizedBox(
                          width: 20,
                          height: 20,
                          child: CircularProgressIndicator(
                            strokeWidth: 2.2,
                            color: Colors.white,
                          ),
                        )
                      : const Text(
                          'Apply & Re-Reflow Book',
                          style: TextStyle(fontWeight: FontWeight.w700),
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
