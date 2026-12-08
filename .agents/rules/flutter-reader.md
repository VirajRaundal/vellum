---
trigger: glob
globs: "lib/**/*.dart, pubspec.yaml"
description: "Flutter 120fps pagination, Riverpod state, and memory management rules."
---

- NEVER call `TextPainter.layout()` inside `Isolate.run()`. Only JSON/MessagePack decoding runs in background Dart isolates; `TextPainter` pagination runs on the UI isolate in <=2.5ms time-sliced chunks.
- Always clip whole-block `TextPainter`s using `clipTop`/`clipBottom` rather than substring slicing so `TextAlign.justify` stays flush across page boundaries.
- Explicitly call `.dispose()` on every evicted `TextPainter` and every dismissed `ui.Image` GPU texture (X-Ray Source Peek, Reflow Studio preview).
- Isolate HUD chrome state from pagination state and wrap `PageView` items in `RepaintBoundary`.
