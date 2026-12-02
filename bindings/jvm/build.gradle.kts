plugins {
    alias(libs.plugins.kotlin.jvm) apply false
}

// The version follows the Rust workspace (`[workspace.package]` in Cargo.toml).
val repoRoot: File = rootDir.resolve("../..").canonicalFile
val cargoVersion: String = repoRoot.resolve("Cargo.toml").readLines()
    .firstNotNullOfOrNull { Regex("""^version = "(.+)"""").find(it)?.groupValues?.get(1) }
    ?: error("no version in ${repoRoot.resolve("Cargo.toml")}")

allprojects {
    group = "rs.morse"
    version = cargoVersion
    extra["repoRoot"] = repoRoot
}
