use criterion::{criterion_group, criterion_main, Criterion};
use morse_eval::cer;
use std::hint::black_box;

fn bench(c: &mut Criterion) {
    let r: String = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG ".repeat(23).chars().take(1000).collect();
    let h: String = r.chars().enumerate().map(|(i, ch)| if i % 37 == 0 { 'E' } else { ch }).collect();
    c.bench_function("cer_1k_chars", |b| b.iter(|| cer(black_box(&r), black_box(&h))));
}

criterion_group!(benches, bench);
criterion_main!(benches);
