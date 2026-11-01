import java.io.File

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.ksp)
}

android {
    namespace = "com.example.opennotes"
    compileSdk {
        version = release(37)
    }
    // For building the Rust core (see `cargoNdk` below).
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "com.example.opennotes"
        minSdk = 35
        targetSdk = 37
        // Versions of all Open Notes builds come from scripts/version.sh (decision 0020): the name
        // is v<commit date>-<hash>[-dirty], the code the commit time in minutes.
        fun version(vararg args: String) = providers.exec {
            commandLine("sh", rootDir.resolve("../scripts/version.sh").path, *args)
            isIgnoreExitValue = true
        }.standardOutput.asText.map { it.trim() }.getOrElse("")
        versionCode = version("code").toIntOrNull()?.takeIf { it > 0 } ?: 1
        versionName = version().ifEmpty { "unknown" }

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        // The ABIs the Rust core is built for (`cargoNdk`); drops the extra ones bundled by JNA.
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    buildTypes {
        release {
            optimization {
                enable = true
                packageScope = setOf("androidx.**", "kotlin.**", "kotlinx.**")
            }
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
}

ksp {
    arg("room.schemaLocation", "$projectDir/schemas")
    arg("room.generateKotlin", "true")
}

dependencies {
    implementation(project(":core"))
    // JNA (used by the generated bindings of the Rust core), with its Android native libraries.
    implementation(variantOf(libs.jna) { artifactType("aar") })

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.work.runtime.ktx)
    // Fingerprint / screen lock before sensitive sync actions (AOSP library, no Play services).
    implementation(libs.androidx.biometric)
    // Scanning pairing QR codes (ZXing, Apache-2.0, no Play services).
    implementation(libs.zxing.android.embedded)
    implementation(libs.androidx.room.runtime)
    implementation(libs.androidx.room.ktx)
    ksp(libs.androidx.room.compiler)
    // Encrypted SQLite (database encryption at rest); open source, no Google Play services.
    implementation(libs.sqlcipher.android)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.coil.compose)
    // Only needed for the XML splash/window theme (Theme.Material3.DayNight.NoActionBar).
    implementation(libs.material)

    debugImplementation(libs.androidx.compose.ui.tooling)

    testImplementation(libs.junit)
    testImplementation(libs.kotlin.test)
    testImplementation(libs.jna)
    androidTestImplementation(libs.androidx.junit)
    androidTestImplementation(libs.androidx.espresso.core)
    androidTestImplementation(libs.androidx.room.testing)
}

// The Rust core (../../core) compiled for the device ABIs with cargo-ndk and packaged as
// jniLibs. Needs rustup targets aarch64-linux-android, armv7-linux-androideabi,
// x86_64-linux-android and `cargo install cargo-ndk` (see android/CLAUDE.md).
abstract class CargoNdkTask : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val rustSources: ConfigurableFileCollection

    @get:Internal
    abstract val repoRoot: DirectoryProperty

    @get:Internal
    abstract val ndkDirectory: DirectoryProperty

    @get:Input
    abstract val cargoHome: Property<String>

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @get:Inject
    abstract val exec: ExecOperations

    @TaskAction
    fun build() {
        val cargoBin = "${cargoHome.get()}/bin"
        exec.exec {
            workingDir = repoRoot.get().asFile
            environment("PATH", "$cargoBin:${System.getenv("PATH")}")
            environment("ANDROID_NDK_HOME", ndkDirectory.get().asFile.path)
            commandLine(
                "$cargoBin/cargo", "ndk",
                "-t", "arm64-v8a", "-t", "armeabi-v7a", "-t", "x86_64",
                "-P", "35", "-o", outputDir.get().asFile.path,
                "build", "--release", "-p", "opennotes-ffi",
            )
        }
    }
}

// The color themes of all Open Notes apps (design/palette.json) as Compose color schemes.
abstract class GeneratePaletteTask : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val palette: RegularFileProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        @Suppress("UNCHECKED_CAST")
        val json = groovy.json.JsonSlurper().parse(palette.get().asFile) as Map<String, Any>
        val default = json.getValue("default") as String

        @Suppress("UNCHECKED_CAST")
        val themes = json.getValue("themes") as List<Map<String, Any>>
        require(themes.any { it["id"] == default }) { "default theme $default is missing" }

        fun scheme(theme: Map<String, Any>, name: String, builder: String): String {
            @Suppress("UNCHECKED_CAST")
            val roles = theme.getValue(name) as Map<String, String>
            val args = roles.entries.joinToString("\n") { (role, hex) -> "            $role = Color(0xFF${hex.removePrefix("#")})," }
            return "        $name = $builder(\n$args\n        ),\n"
        }
        val entries = themes.joinToString("") { theme ->
            "    ColorTheme(\n        id = \"${theme["id"]}\",\n        name = \"${theme["name"]}\",\n" +
                scheme(theme, "light", "lightColorScheme") + scheme(theme, "dark", "darkColorScheme") + "    ),\n"
        }
        val file = outputDir.get().file("com/example/opennotes/ui/theme/Palette.kt").asFile
        file.parentFile.mkdirs()
        file.writeText(
            "// Generated from design/palette.json by the generatePalette task. Do not edit.\n" +
                "package com.example.opennotes.ui.theme\n\n" +
                "import androidx.compose.material3.ColorScheme\n" +
                "import androidx.compose.material3.darkColorScheme\n" +
                "import androidx.compose.material3.lightColorScheme\n" +
                "import androidx.compose.ui.graphics.Color\n\n" +
                "/** A color theme with its light and dark scheme; [id] is stored in the settings, never renamed. */\n" +
                "class ColorTheme(val id: String, val name: String, val light: ColorScheme, val dark: ColorScheme)\n\n" +
                "const val DEFAULT_COLOR_THEME = \"$default\"\n\n" +
                "val ColorThemes: List<ColorTheme> = listOf(\n$entries)\n",
        )
    }
}

val monorepoRoot = layout.projectDirectory.dir("../..")
val generatePalette = tasks.register<GeneratePaletteTask>("generatePalette") {
    palette.set(monorepoRoot.file("design/palette.json"))
    outputDir.set(layout.buildDirectory.dir("generated/palette"))
}
val cargoHomeDir = providers.environmentVariable("CARGO_HOME").orElse("${System.getProperty("user.home")}/.cargo")
val cargoNdk = tasks.register<CargoNdkTask>("cargoNdk") {
    group = "rust"
    repoRoot.set(monorepoRoot)
    // Every workspace crate opennotes-ffi depends on: a change in any of them must rebuild it.
    rustSources.from(
        monorepoRoot.dir("core/opennotes-core"), monorepoRoot.dir("core/opennotes-ffi"), monorepoRoot.dir("core/opennotes-math"),
        monorepoRoot.dir("core/opennotes-sync"), monorepoRoot.dir("core/opennotes-sync-client"),
        monorepoRoot.dir("core/opennotes-version"),
        monorepoRoot.file("Cargo.toml"), monorepoRoot.file("Cargo.lock"),
    )
    ndkDirectory.set(androidComponents.sdkComponents.ndkDirectory)
    cargoHome.set(cargoHomeDir)
    outputDir.set(layout.buildDirectory.dir("rustJniLibs"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoNdk, CargoNdkTask::outputDir)
        (variant.sources.kotlin ?: variant.sources.java)?.addGeneratedSourceDirectory(generatePalette, GeneratePaletteTask::outputDir)
    }
}

// Shared conformance fixtures of all Open Notes components (spec/test-vectors). JVM unit tests
// load the Rust core built for this machine by `:core:buildRustHost`.
val testVectors = layout.projectDirectory.dir("../../spec/test-vectors")
tasks.withType<Test>().configureEach {
    dependsOn(":core:buildRustHost")
    systemProperty("jna.library.path", monorepoRoot.dir("target/debug").asFile.path)
    systemProperty("openNotes.testVectors", testVectors.asFile.absolutePath)
    inputs.dir(testVectors)
}
