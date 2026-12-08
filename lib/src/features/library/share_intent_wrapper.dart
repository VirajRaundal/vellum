import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:receive_sharing_intent/receive_sharing_intent.dart';
import 'package:vellum/src/features/library/state/library_controller.dart';

class ShareIntentWrapper extends ConsumerStatefulWidget {
  final Widget child;

  const ShareIntentWrapper({super.key, required this.child});

  @override
  ConsumerState<ShareIntentWrapper> createState() => _ShareIntentWrapperState();
}

class _ShareIntentWrapperState extends ConsumerState<ShareIntentWrapper> {
  StreamSubscription<List<SharedMediaFile>>? _mediaSub;

  @override
  void initState() {
    super.initState();
    _initShareListeners();
  }

  Future<void> _initShareListeners() async {
    try {
      _mediaSub = ReceiveSharingIntent.instance.getMediaStream().listen(
        _handleSharedFiles,
        onError: (_) {},
      );

      final initialMedia =
          await ReceiveSharingIntent.instance.getInitialMedia();
      if (!mounted) return;
      if (initialMedia.isNotEmpty) {
        await _handleSharedFiles(initialMedia);
        await ReceiveSharingIntent.instance.reset();
      }
    } catch (_) {
      // Ignore on unsupported desktop/widget-test platforms.
    }
  }

  Future<void> _handleSharedFiles(List<SharedMediaFile> files) async {
    final pdfPaths = files
        .map((f) => f.path)
        .where(
          (path) =>
              path.isNotEmpty && path.toLowerCase().endsWith('.pdf'),
        )
        .toList();
    if (pdfPaths.isEmpty || !mounted) return;
    await ref.read(libraryControllerProvider.notifier).importPdfPaths(pdfPaths);
  }

  @override
  void dispose() {
    _mediaSub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
