import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:vellum/main.dart';
import 'package:vellum/src/rust/api/simple.dart';
import 'package:vellum/src/rust/frb_generated.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());
  testWidgets('Can call rust function and render Vellum shell', (
    WidgetTester tester,
  ) async {
    expect(greet(name: 'Tom'), 'Hello, Tom!');
    await tester.pumpWidget(const ProviderScope(child: VellumApp()));
    expect(find.text('Vellum Core Ready'), findsOneWidget);
  });
}
