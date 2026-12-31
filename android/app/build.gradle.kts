plugins {
  id("com.android.application")
  id("androidx.baselineprofile")
  id("org.jetbrains.dokka")
  id("org.jetbrains.kotlin.plugin.compose")
  id("org.jetbrains.kotlin.plugin.serialization")
  id("com.google.dagger.hilt.android")
  id("com.google.devtools.ksp")
  id("dev.detekt")
}

detekt {
  config.setFrom(files("../detekt.yml"))
  buildUponDefaultConfig = true
  allRules = false
}

dependencies {
  detektPlugins("dev.detekt:detekt-rules-ktlint-wrapper:2.0.0-alpha.8")
  detektPlugins("dev.detekt:detekt-rules-libraries:2.0.0-alpha.8")
  detektPlugins("dev.detekt:detekt-rules-ruleauthors:2.0.0-alpha.8")
}

android {
  namespace = "terminal.emulator"
  compileSdk = 37
  // Compose 2026.11.01 的 ui-android 1.13.0 要求编译于 API 37.1 及以上：
  // android-37.1 仍是 API 37（同一 API 级别的小版本），故只补次版本号。
  compileSdkMinor = 1

  signingConfigs {
    create("testkey") {
      storeFile = file("aosp-testkey.p12")
      storePassword = "android"
      keyAlias = "testkey"
      keyPassword = "android"
    }
  }

  defaultConfig {
    applicationId = "com.termux"
    minSdk = 31
    targetSdk = 28
    versionCode = 2000
    versionName = "0.1.0"
    signingConfig = signingConfigs.getByName("testkey")
    // Termux 引导程序按 com.termux 的 prefix 构建，共存包无法直接使用，隐藏其预设入口。
    buildConfigField("boolean", "TERMUX_BOOTSTRAP_PRESET", "true")

    testInstrumentationRunner = "io.cucumber.android.runner.CucumberAndroidJUnitRunner"
    testInstrumentationRunnerArguments["cucumberUseAndroidJUnitRunner"] = "true"
    testInstrumentationRunnerArguments["notClass"] = "com.termux.test.CucumberOptionsClass"
    ndk {
      abiFilters += listOf("arm64-v8a", "x86_64")
    }
  }

  buildTypes {
    debug {
      isMinifyEnabled = false
      isDebuggable = true
      signingConfig = signingConfigs.getByName("testkey")
    }
    release {
      isMinifyEnabled = true
      isShrinkResources = true
      signingConfig = signingConfigs.getByName("testkey")
      proguardFiles(
        getDefaultProguardFile("proguard-android-optimize.txt"),
        "proguard-rules.pro",
      )
    }
    // 与 release 同配置但独立包名（.nix），可与主包共存；Termux 引导预设不可用。
    create("nix") {
      initWith(getByName("release"))
      applicationIdSuffix = ".nix"
      buildConfigField("boolean", "TERMUX_BOOTSTRAP_PRESET", "false")
      matchingFallbacks += listOf("release")
    }
  }

  publishing {
    singleVariant("release")
  }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
  }

  buildFeatures {
    compose = true
    buildConfig = true
  }

  testOptions {
    unitTests.isIncludeAndroidResources = true
    unitTests.isReturnDefaultValues = true
  }

  sourceSets.named("main").get().jniLibs.directories.add("src/main/jniLibs")

  packaging {
    jniLibs {
      useLegacyPackaging = true
      keepDebugSymbols += listOf("**/libnative.so")
    }
  }
}

baselineProfile {
  automaticGenerationDuringBuild = false
  saveInSrc = true
}

configurations {
  all {
    resolutionStrategy {
      // 传递依赖只请求 1.0.0/1.1.0，按 BUILD「依赖使用最新稳定版本」抬到 1.3.0。
      force("androidx.concurrent:concurrent-futures:1.3.0")
      // Hilt 2.61 内置的 metadata 解析器只认到 2.4，跟随 Kotlin 版本覆盖。
      force("org.jetbrains.kotlin:kotlin-metadata-jvm:2.5.0")
    }
  }
}

dependencies {
  val composeBom = platform("androidx.compose:compose-bom:2026.12.00")
  implementation(composeBom)

  implementation("androidx.core:core-ktx:1.20.0")
  implementation("androidx.core:core-splashscreen:1.2.0")
  implementation("org.jetbrains.kotlinx:kotlinx-collections-immutable:0.5.2")
  implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.12.0-rc01")
  implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.12.0-rc01")
  implementation("androidx.lifecycle:lifecycle-runtime-compose:2.12.0-rc01")
  implementation("androidx.activity:activity-compose:1.14.0-alpha03")

  implementation("androidx.compose.ui:ui")
  implementation("androidx.compose.ui:ui-graphics")
  implementation("androidx.compose.material3:material3")
  implementation("androidx.compose.material:material-icons-extended")
  implementation("androidx.compose.foundation:foundation")

  implementation("com.google.dagger:hilt-android:2.61")
  ksp("com.google.dagger:hilt-android-compiler:2.61")
  // 代码只用到 `androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel`；
  // 直接依赖该产物，避免 navigation-compose 整条依赖栈。
  implementation("androidx.hilt:hilt-lifecycle-viewmodel-compose:1.4.0")

  implementation("androidx.datastore:datastore-preferences:1.3.0")
  implementation("me.zhanghai.compose.preference:preference:2.2.0")

  implementation("de.peilicke.sascha:log4k:1.7.2")
  implementation("com.squareup.okhttp3:okhttp:5.5.1")
  // match 表达式来自远程控制客户端：RE2/J 线性时间匹配，杜绝病态正则的回溯爆炸。
  implementation("com.google.re2j:re2j:1.9")
  testImplementation("com.squareup.okhttp3:mockwebserver3:5.5.1")
  testImplementation("com.squareup.okhttp3:okhttp-tls:5.5.1")
  debugImplementation("com.squareup.leakcanary:leakcanary-android:3.0-alpha-9")

  testImplementation("junit:junit:4.13.2")
  // Android 的 `org.json` 在 JVM 单测里是空桩；用官方实现跑同一套词法。
  testImplementation("org.json:json:20261213")
  testImplementation("io.mockk:mockk:1.14.13")
  testImplementation("app.cash.turbine:turbine:1.2.1")
  testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")

  implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
  implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")

  releaseImplementation("androidx.profileinstaller:profileinstaller:1.4.1")
  testImplementation("org.robolectric:robolectric:4.19-beta-1")
  testImplementation(composeBom)
  testImplementation("androidx.compose.ui:ui-test-junit4")
  testImplementation("androidx.compose.ui:ui-test-manifest")
  testImplementation("androidx.test:core:1.8.0-alpha04")

  lintChecks("com.slack.lint.compose:compose-lint-checks:1.6.1")
  lintChecks("com.slack.lint:slack-lint-checks:0.11.1")

  androidTestImplementation("androidx.test.ext:junit:1.4.0-alpha04")
  androidTestImplementation("androidx.test.espresso:espresso-core:3.8.0-alpha04")
  androidTestImplementation("androidx.test.espresso:espresso-contrib:3.8.0-alpha04")
  androidTestImplementation("androidx.test.espresso:espresso-intents:3.8.0-alpha04")
  androidTestImplementation("androidx.test.uiautomator:uiautomator:2.4.1")
  androidTestImplementation("androidx.test:runner:1.8.0-alpha04")
  androidTestImplementation("androidx.test:rules:1.8.0-alpha04")
  androidTestImplementation(composeBom)
  androidTestImplementation("androidx.compose.ui:ui-test-junit4")
  androidTestImplementation("androidx.compose.ui:ui-test-manifest")
  androidTestImplementation("com.google.dagger:hilt-android-testing:2.61")
  kspAndroidTest("com.google.dagger:hilt-android-compiler:2.61")

  androidTestImplementation("io.cucumber:cucumber-android:7.19.0")

  baselineProfile(project(":baselineprofile"))
}

tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
  compilerOptions {
    allWarningsAsErrors.set(true)
  }
}

tasks
  .withType<Test>()
  .matching { it.name == "testDebugUnitTest" }
  .configureEach {
    jvmArgs("-Djava.library.path=")
  }

/**
 * 发布构建必须真的剥离调试级日志调用点。
 *
 * 判据是 R8 的映射文件：调用点还在时，映射里会出现 `LogUtil.debug` 的行号帧。
 * 规则写错（`assumenosideeffects` 的成员签名与编译产物不符）时规则静默匹配不到
 * 任何成员，调用点原样留在发布 APK 里；而这条规则成立的前提是「发布构建里调试级
 * 永远不生效」（见 `LogLevel.availableLevels`），前提失守比不剥离更糟。
 */
fun registerDebugLogStrippingCheck(variant: String) {
  val capitalized = variant.replaceFirstChar { it.uppercase() }
  val mapping = layout.buildDirectory.file("outputs/mapping/$variant/mapping.txt")
  val check =
    tasks.register("verify${capitalized}DebugLogsStripped") {
      group = "verification"
      description = "Asserts that the $variant build strips debug log call sites."
      dependsOn("minify${capitalized}WithR8")
      doLast {
        val mappingFile = mapping.get().asFile
        check(mappingFile.isFile) { "The R8 mapping file is missing: $mappingFile" }
        val content = mappingFile.readText()
        check(content.contains("terminal.emulator.runtime.LogUtil")) {
          "The R8 mapping has no LogUtil entry, so it cannot prove anything: $mappingFile"
        }
        check("LogUtil.debug" !in content) {
          "The $variant build still keeps debug log call sites (R8 mapping has LogUtil.debug). " +
            "Check the assumenosideeffects member signatures in proguard-rules.pro."
        }
      }
    }
  tasks.matching { it.name == "assemble$capitalized" }.configureEach {
    dependsOn(check)
  }
}

registerDebugLogStrippingCheck("release")
registerDebugLogStrippingCheck("nix")

val reportConnectedFailures = tasks.register("reportConnectedFailures") {
  description = "Prints connected-test failure names and messages from UTP XML results."
  doLast {
    val resultsDir =
      layout.buildDirectory
        .dir("outputs/androidTest-results/connected")
        .get()
        .asFile
    val reports = resultsDir.walkTopDown().filter { it.isFile && it.extension == "xml" }.toList()
    // 零用例 = 这一轮什么都没跑（APK 安装失败、用例过滤器写错、UTP 没连上设备）。
    // AGP 对「runner 启动前就失败」不会把主任务标红——实测 adb install 找不到 APK
    // 时 `connectedDebugAndroidTest` 仍报 BUILD SUCCESSFUL、只把异常塞进输出。
    // 那会让 CI 在一条测试都没跑的情况下静默变绿，故这里必须抛错；
    // docs/specification/TESTING.md 明确要求缺依赖时失败而不是跳过。
    if (reports.isEmpty()) {
      throw GradleException("connected tests produced no UTP XML results under ${resultsDir.path}")
    }
    var failed = 0
    var executed = 0
    val documentBuilder = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder()
    reports.forEach { report ->
      val document = documentBuilder.parse(report)
      val cases = document.getElementsByTagName("testcase")
      executed += cases.length
      for (index in 0 until cases.length) {
        val testCase = cases.item(index) as org.w3c.dom.Element
        val failures = testCase.getElementsByTagName("failure")
        val errors = testCase.getElementsByTagName("error")
        val detail = if (failures.length > 0) {
          failures.item(0)
        } else if (errors.length > 0) {
          errors.item(0)
        } else {
          null
        }
        if (detail != null) {
          failed++
          println("connected-failure: ${testCase.getAttribute("classname")}#${testCase.getAttribute("name")}")
          println("connected-failure-message: ${detail.textContent.trim().take(600)}")
        }
      }
    }
    println("connected-failures: $failed failed in ${reports.size} report files, $executed cases executed")
    if (executed == 0) {
      throw GradleException("connected tests executed 0 cases; nothing ran. Results: ${resultsDir.path}")
    }
  }
}

tasks
  .matching { it.name == "connectedDebugAndroidTest" }
  .configureEach {
    finalizedBy(reportConnectedFailures)
  }
