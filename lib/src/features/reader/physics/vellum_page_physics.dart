import 'package:flutter/material.dart';

class VellumPagePhysics extends PageScrollPhysics {
  const VellumPagePhysics({super.parent});

  @override
  VellumPagePhysics applyTo(ScrollPhysics? ancestor) =>
      VellumPagePhysics(parent: buildParent(ancestor));

  @override
  SpringDescription get spring => const SpringDescription(
        mass: 0.75,
        stiffness: 360.0,
        damping: 33.0,
      );

  @override
  double get minFlingVelocity => 180.0;

  @override
  bool get allowImplicitScrolling => false;
}
