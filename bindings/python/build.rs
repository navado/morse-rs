fn main() {
    // macOS: leave the Python symbols undefined (resolved by the interpreter
    // at import), so a plain `cargo build --workspace` links too.
    pyo3_build_config::add_extension_module_link_args();
}
