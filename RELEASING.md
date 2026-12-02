# Releasing morse-rs

## Once: set the repository owner

The URLs in `Cargo.toml`, `README.md`, `bindings/python/pyproject.toml` and
`bindings/wasm/package.json` point at `https://github.com/navado/morse-rs`.
Replace the placeholder with the GitHub user or organisation that hosts the
repository, check the diff and commit it:

```sh
scripts/set-owner.sh <github-user>   # lists every file it changed; a second run changes nothing
git diff
```

## Each release

1. Set `version` in `[workspace.package]` of `Cargo.toml` (the wheel, the
   npm `package.json`, the archive names and the JVM jars follow it; update
   `bindings/wasm/package.json` by hand) and date the `CHANGELOG.md` entry.
2. Build locally for this machine: `scripts/build-release.sh` writes every
   artefact and `SHA256SUMS` to `dist/` (the JVM jar only with a JDK).
3. Dry run on GitHub: run the Release workflow by hand (Actions > Release >
   Run workflow, or `gh workflow run release.yml --ref main`). It runs the
   whole CI workflow (`ci.yml` through `workflow_call`) and every build,
   and leaves the artefacts on the run. It does not publish: the `publish`
   job runs only when the event is a pushed `v*` tag, so a manual run never
   creates a release, even one started on a tag.
4. Tag and push: `git tag v<ver> && git push origin v<ver>`. The workflow
   runs the CI checks, builds everything, and publishes a GitHub release
   with all files and `SHA256SUMS` only if the checks and builds pass.

## What is built

| Artefact | Targets |
|---|---|
| `morse-rs-<ver>-<target>.tar.gz` / `.zip`: the `morse` CLI | Linux x86_64 and aarch64 (no microphone input), macOS x86_64 and aarch64, Windows x86_64 (with microphone input) |
| `morse-rs-<ver>-<target>-capture.tar.gz` | Linux x86_64 and aarch64 with `morse listen` from the microphone; needs `libasound.so.2` (`libasound2` / `alsa-lib`) at run time |
| `morse-rs-c-<ver>-<target>.tar.gz`: `libmorse` and `morse.h` | the five CLI targets |
| `morse-rs-wasm-<ver>.tar.gz` | one, platform independent |
| `morse_rs-<ver>-cp39-abi3-*.whl`, `morse_rs-<ver>.tar.gz` (sdist) | Linux (manylinux 2.28) x86_64 and aarch64, macOS x86_64 and arm64, Windows x64 |
| `morse-rs-jvm-<ver>-<target>.jar`: Kotlin/Java library with that target's native library | the five CLI targets |
| `morse-rs-jvm-<ver>.jar`: the same with all five native libraries (job `jvm-all`, merged from the per-target jars) | one, for all five targets |

CI (`ci.yml`) also builds the sdist and checks that it holds the licence
files, and runs `scripts/build-release.sh cli c` for a cross target
(x86_64 macOS on an arm64 runner).

## Registries

Nothing is published to crates.io, PyPI, npm or Maven Central by the
workflow; the files are attached to the GitHub release.

- **crates.io.** `morse-cli` has `publish = false`: its build script
  bundles the language packs from `../../packs`, which a crates.io package
  cannot carry, so `cargo install` from crates.io would give a CLI without
  packs. Install it from source (`cargo install --locked --path
  crates/morse-cli`) or from the release binaries. `morse-eval`
  (repository tools), `morse-wasm` (shipped as `morse.wasm`) and the
  binding crates are `publish = false` too. The library crates
  (`morse-core`, `morse-synth`, `morse-decoder`) could be published later;
  their workspace path dependencies would first need a `version`.
- **Maven Central.** Not set up. The JVM jars would need a group id under
  a verified namespace, GPG signing, sources and javadoc jars, and a POM
  that lists JNA and kotlin-stdlib (the jars do not bundle them). Until
  then use the release jars or build with `bindings/jvm/gradlew`.
- **Licences.** The library crates, the C library, the wheel, the JVM
  jars and the WebAssembly module are MIT and contain no language packs.
  The `morse` CLI bundles all packs, so it is `MIT AND CC-BY-SA-4.0 AND Unicode-3.0` and
  its archives carry `LICENSE-packs` and `SOURCES-packs.md`.
