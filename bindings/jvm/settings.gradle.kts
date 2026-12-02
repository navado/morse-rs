// JVM (Kotlin and Java) bindings of morse-rs: the library (`morse-rs`) and
// two example programs. See README.md.
rootProject.name = "morse-rs-jvm"

dependencyResolutionManagement {
    repositories {
        mavenCentral()
    }
}

include("morse-rs", "examples:kotlin", "examples:java")
