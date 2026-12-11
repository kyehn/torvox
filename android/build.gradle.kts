plugins {
  id("com.android.application") version "9.6.0-alpha08" apply false
  id("com.android.library") version "9.6.0-alpha08" apply false
  id("com.android.test") version "9.6.0-alpha08" apply false
  id("org.jetbrains.dokka") version "2.3.1" apply false
  // Hilt 2.61 内置的 kotlin-metadata-jvm 只认到 2.4；按 Dagger #5415 的官方规避方式
  // 在 app 的 KSP 依赖上强制跟随 Kotlin 版本。
  id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
  id("org.jetbrains.kotlin.plugin.serialization") version "2.5.0" apply false
  id("com.google.dagger.hilt.android") version "2.61" apply false
  id("com.google.devtools.ksp") version "2.3.15" apply false
  id("com.diffplug.spotless") version "8.12.0" apply false
  id("dev.detekt") version "2.0.0-alpha.8" apply false
  id("androidx.benchmark") version "1.6.0-alpha03" apply false
  id("androidx.baselineprofile") version "1.6.0-alpha03" apply false
  id("io.github.ben-manes.versions") version "0.67.0" apply false
}

val nativeBuildInputs = System.getenv("nativeBuildInputs")
if (System.getenv("IN_NIX_SHELL") != "impure" ||
    System.getenv("NIX_BUILD_TOP")?.startsWith("/tmp/nix-shell.") != true ||
    nativeBuildInputs == null ||
    !nativeBuildInputs.startsWith("/nix/store/") ||
    nativeBuildInputs.length <= 1000
) {
  throw GradleException("Must run inside nix develop")
}

subprojects {
  apply(plugin = "com.diffplug.spotless")
  configure<com.diffplug.gradle.spotless.SpotlessExtension> {
    kotlin {
      ktlint("1.8.0")
          .editorConfigOverride(
              mapOf(
                  "ktlint_function_naming_ignore_when_annotated_with" to "Composable",
                  "max_line_length" to "120",
              ),
          )
      target("src/**/*.kt")
      targetExclude("**/build/**")
    }
    kotlinGradle {
      ktlint()
          .editorConfigOverride(
              mapOf(
                  "max_line_length" to "300",
                  "indent_size" to "2",
                  "indent_style" to "space",
              ),
          )
      target("*.gradle.kts")
    }
  }
}

apply(plugin = "io.github.ben-manes.versions")
