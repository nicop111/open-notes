// Kotlin side of the Open Notes core: the in-memory note model used by the Android editor, plus
// the generated UniFFI bindings of the Rust core (`../../core`). Format, derived values, records,
// encryption and backups are implemented once in Rust and called from here.
import java.io.File

plugins {
    alias(libs.plugins.kotlin.jvm)
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

val repoRoot: File = layout.projectDirectory.dir("../..").asFile.canonicalFile
val cargoHome = providers.environmentVariable("CARGO_HOME").getOrElse("${System.getProperty("user.home")}/.cargo")
val hostLibName = when {
    System.getProperty("os.name").startsWith("Mac") -> "libopennotes_ffi.dylib"
    System.getProperty("os.name").startsWith("Windows") -> "opennotes_ffi.dll"
    else -> "libopennotes_ffi.so"
}
// Every workspace crate opennotes-ffi depends on: a change in any of them must rebuild it.
val rustSources = listOf(
    "core/opennotes-core", "core/opennotes-ffi", "core/opennotes-math", "core/opennotes-sync", "core/opennotes-sync-client",
    "Cargo.toml", "Cargo.lock",
).map { File(repoRoot, it) }

// Builds the Rust core for this machine: used to generate the bindings and by JVM unit tests.
val buildRustHost by tasks.registering(Exec::class) {
    group = "rust"
    workingDir = repoRoot
    environment("PATH", "$cargoHome/bin:${System.getenv("PATH")}")
    commandLine("$cargoHome/bin/cargo", "build", "-q", "-p", "opennotes-ffi", "--features", "cli")
    inputs.files(rustSources).withPropertyName("rustSources")
    outputs.file(File(repoRoot, "target/debug/$hostLibName"))
    outputs.file(File(repoRoot, "target/debug/uniffi-bindgen"))
}

val uniffiOut = layout.buildDirectory.dir("generated/uniffi/kotlin")
val generateUniffiKotlin by tasks.registering(Exec::class) {
    group = "rust"
    dependsOn(buildRustHost)
    workingDir = repoRoot
    environment("PATH", "$cargoHome/bin:${System.getenv("PATH")}")
    commandLine(
        File(repoRoot, "target/debug/uniffi-bindgen").path, "generate",
        "--library", File(repoRoot, "target/debug/$hostLibName").path,
        "--language", "kotlin", "--no-format", "--out-dir", uniffiOut.get().asFile.path,
    )
    inputs.file(File(repoRoot, "target/debug/$hostLibName"))
    inputs.file(File(repoRoot, "core/opennotes-ffi/uniffi.toml"))
    outputs.dir(uniffiOut)
}

kotlin.sourceSets.named("main") { kotlin.srcDir(generateUniffiKotlin) }

dependencies {
    // Android apps add the `@aar` variant (with Android native dispatch libraries) themselves.
    compileOnly(libs.jna)
    testImplementation(libs.jna)
    testImplementation(libs.kotlinx.serialization.json)
    testImplementation(libs.kotlin.test)
    testImplementation(libs.junit)
}

// Shared conformance fixtures of all Open Notes components (spec/test-vectors), run here through
// the Kotlin model and the bindings.
val testVectors = layout.projectDirectory.dir("../../spec/test-vectors")
tasks.test {
    dependsOn(buildRustHost)
    systemProperty("jna.library.path", File(repoRoot, "target/debug").path)
    systemProperty("openNotes.testVectors", testVectors.asFile.absolutePath)
    inputs.dir(testVectors)
}
