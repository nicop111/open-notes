// Platform-independent note model and logic.
// Only depends on the Kotlin stdlib and kotlinx.serialization so it can be moved
// to a Kotlin Multiplatform `commonMain` source set when other platforms are added.
plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.serialization)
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

dependencies {
    implementation(libs.kotlinx.serialization.json)
    testImplementation(libs.kotlin.test)
    testImplementation(libs.junit)
}

// Shared conformance fixtures of all Open Notes components (spec/test-vectors).
// `./gradlew :core:test -PupdateVectors` regenerates their expected values from this implementation.
val testVectors = layout.projectDirectory.dir("../../spec/test-vectors")
val updateVectors = providers.gradleProperty("updateVectors").isPresent
tasks.test {
    systemProperty("openNotes.testVectors", testVectors.asFile.absolutePath)
    systemProperty("openNotes.updateVectors", updateVectors.toString())
    inputs.dir(testVectors)
    if (updateVectors) outputs.upToDateWhen { false }
}
