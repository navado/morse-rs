// ./gradlew :examples:java:run --args="clip.wav [config.json]"
plugins {
    application
}

dependencies {
    implementation(project(":morse-rs"))
}

tasks.withType<JavaCompile>().configureEach {
    options.release = 17
}

application {
    mainClass = "rs.morse.examples.Decode"
}

// relative paths in --args are taken from the directory gradlew was started
// in: $PWD, which `-p` does not change (else Gradle's start directory)
tasks.named<JavaExec>("run") {
    workingDir = providers.environmentVariable("PWD").map { File(it) }.getOrElse(gradle.startParameter.currentDir)
}
