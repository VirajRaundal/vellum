import 'dart:async';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:screen_brightness/screen_brightness.dart';

class ReaderGestureLayer extends StatefulWidget {
  final Widget child;
  final bool isHudVisible;
  final bool Function(Offset localPosition) onTryContentHitTest;
  final VoidCallback onToggleHud;
  final VoidCallback onPreviousPage;
  final VoidCallback onNextPage;
  final ValueChanged<Offset> onLongPressWord;
  final ValueChanged<Offset> onXRaySourcePeek;

  const ReaderGestureLayer({
    super.key,
    required this.child,
    required this.isHudVisible,
    required this.onTryContentHitTest,
    required this.onToggleHud,
    required this.onPreviousPage,
    required this.onNextPage,
    required this.onLongPressWord,
    required this.onXRaySourcePeek,
  });

  @override
  State<ReaderGestureLayer> createState() => _ReaderGestureLayerState();
}

class _ReaderGestureLayerState extends State<ReaderGestureLayer> {
  final Map<int, Offset> _downPositions = {};
  final Map<int, Offset> _lastPositions = {};
  bool _twoFingerCandidate = false;
  bool _twoFingerMovedTooFar = false;
  int _twoFingerStartMs = 0;
  int _suppressTapUntilMs = 0;
  Offset? _twoFingerFirstDown;
  Offset? _twoFingerSecondDown;

  double? _brightnessOverlayValue;
  double _activeBrightness = 0.5;
  Timer? _brightnessHideTimer;

  @override
  void dispose() {
    _brightnessHideTimer?.cancel();
    super.dispose();
  }

  void _handlePointerDown(PointerDownEvent event) {
    final now = DateTime.now().millisecondsSinceEpoch;
    _downPositions[event.pointer] = event.localPosition;
    _lastPositions[event.pointer] = event.localPosition;

    if (_downPositions.length == 2) {
      final pts = _downPositions.values.toList();
      _twoFingerCandidate = true;
      _twoFingerMovedTooFar = false;
      _twoFingerStartMs = now;
      _twoFingerFirstDown = pts[0];
      _twoFingerSecondDown = pts[1];
    } else if (_downPositions.length > 2) {
      _twoFingerCandidate = false;
    }
  }

  void _handlePointerMove(PointerMoveEvent event) {
    _lastPositions[event.pointer] = event.localPosition;
    final start = _downPositions[event.pointer];
    if (_twoFingerCandidate && start != null) {
      if ((event.localPosition - start).distance > 18.0) {
        _twoFingerMovedTooFar = true;
      }
    }
  }

  void _handlePointerUpOrCancel(PointerEvent event, {required bool cancelled}) {
    _downPositions.remove(event.pointer);
    if (cancelled) {
      _lastPositions.remove(event.pointer);
      _twoFingerCandidate = false;
      return;
    }

    if (_twoFingerCandidate && _downPositions.isEmpty) {
      final elapsedMs =
          DateTime.now().millisecondsSinceEpoch - _twoFingerStartMs;
      if (!_twoFingerMovedTooFar &&
          elapsedMs <= 320 &&
          _twoFingerFirstDown != null &&
          _twoFingerSecondDown != null) {
        final midpoint = (_twoFingerFirstDown! + _twoFingerSecondDown!) / 2.0;
        _suppressTapUntilMs = DateTime.now().millisecondsSinceEpoch + 240;
        widget.onXRaySourcePeek(midpoint);
      }
      _twoFingerCandidate = false;
      _twoFingerFirstDown = null;
      _twoFingerSecondDown = null;
    }
    _lastPositions.remove(event.pointer);
  }

  void _handleTapUp(TapUpDetails details, double width) {
    final now = DateTime.now().millisecondsSinceEpoch;
    if (now < _suppressTapUntilMs) return;

    if (widget.onTryContentHitTest(details.localPosition)) {
      return;
    }
    if (widget.isHudVisible) {
      widget.onToggleHud();
      return;
    }

    final dx = details.localPosition.dx;
    if (dx < width * 0.25) {
      widget.onPreviousPage();
    } else if (dx < width * 0.65) {
      widget.onToggleHud();
    } else {
      widget.onNextPage();
    }
  }

  Future<void> _onBrightnessDragStart(DragStartDetails details) async {
    _brightnessHideTimer?.cancel();
    try {
      _activeBrightness = await ScreenBrightness.instance.application;
    } catch (_) {
      _activeBrightness = _brightnessOverlayValue ?? 0.5;
    }
    if (!mounted) return;
    setState(() => _brightnessOverlayValue = _activeBrightness);
  }

  void _onBrightnessDragUpdate(
    DragUpdateDetails details,
    double viewportHeight,
  ) {
    final delta = -details.delta.dy / math.max(240.0, viewportHeight * 0.55);
    final next = (_activeBrightness + delta).clamp(0.01, 1.0);
    _activeBrightness = next;
    setState(() => _brightnessOverlayValue = next);
    ScreenBrightness.instance
        .setApplicationScreenBrightness(next)
        .catchError((_) {});
  }

  void _onBrightnessDragEnd(DragEndDetails details) {
    _brightnessHideTimer?.cancel();
    _brightnessHideTimer = Timer(const Duration(milliseconds: 650), () {
      if (mounted) {
        setState(() => _brightnessOverlayValue = null);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final height = constraints.maxHeight;
        final edgeStripWidth = math.max(28.0, width * 0.10);

        return Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown: _handlePointerDown,
          onPointerMove: _handlePointerMove,
          onPointerUp: (e) => _handlePointerUpOrCancel(e, cancelled: false),
          onPointerCancel: (e) =>
              _handlePointerUpOrCancel(e, cancelled: true),
          child: Stack(
            children: [
              GestureDetector(
                behavior: HitTestBehavior.translucent,
                onTapUp: (details) => _handleTapUp(details, width),
                onLongPressStart: (details) =>
                    widget.onLongPressWord(details.localPosition),
                child: widget.child,
              ),
              Positioned(
                left: 0,
                top: 0,
                bottom: 0,
                width: edgeStripWidth,
                child: GestureDetector(
                  behavior: HitTestBehavior.translucent,
                  onVerticalDragStart: _onBrightnessDragStart,
                  onVerticalDragUpdate: (d) =>
                      _onBrightnessDragUpdate(d, height),
                  onVerticalDragEnd: _onBrightnessDragEnd,
                ),
              ),
              if (_brightnessOverlayValue != null)
                Positioned(
                  left: 20,
                  top: height * 0.38,
                  child: IgnorePointer(
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 8,
                      ),
                      decoration: BoxDecoration(
                        color: Colors.black.withValues(alpha: 0.78),
                        borderRadius: BorderRadius.circular(20),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(
                            Icons.brightness_6_rounded,
                            color: Colors.amber,
                            size: 18,
                          ),
                          const SizedBox(width: 6),
                          Text(
                            '${(_brightnessOverlayValue! * 100).round()}%',
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 13,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}
