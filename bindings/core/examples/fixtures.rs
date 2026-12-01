//! `cargo run -p morse-bind --features fixtures --example fixtures -- <out_dir>`
//! writes the synthetic audio used by the binding tests (see `morse_bind::fixtures`).

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::args().nth(1).ok_or("usage: fixtures <out_dir>")?);
    let fx = morse_bind::fixtures::write_all(&out)?;
    println!("{} fixtures -> {}", fx.len(), out.display());
    Ok(())
}
