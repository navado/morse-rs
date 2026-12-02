// ./gradlew :examples:kotlin:run --args="clip.wav [config.json]"
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.kotlin.jvm)
    application
}

dependencies {
    implementation(project(":morse-rs"))
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
    }
}

application {
    mainClass = "rs.morse.examples.DecodeKt"
}

// relative paths in --args are taken from the directory gradlew was started
// in: $PWD, which `-p` does not change (else Gradle's start directory)
tasks.named<JavaExec>("run") {
    workingDir = providers.environmentVariable("PWD").map { File(it) }.getOrElse(gradle.startParameter.currentDir)
}
