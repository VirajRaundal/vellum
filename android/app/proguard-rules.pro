# Preserve Vellum platform channels and native JNI bridges under R8 minification.
-keep class com.vellum.reader.** { *; }
-dontwarn java.lang.invoke.StringConcatFactory
