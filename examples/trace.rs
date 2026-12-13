//! Test harness for a mono f32le stream, not linked into the VST.
use pickweave::{
    engine::{Engine, Midi},
    params::*,
};
use std::io::{self, Read};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let rate = args[1].parse::<f64>().unwrap();
    let mut v = defaults();
    v[MODE] = args[2].parse().unwrap();
    v[GUARD] = args[3].parse().unwrap();
    if args.len() > 4 {
        v[GATE] = args[4].parse().unwrap();
    }
    let mut pcm = vec![];
    io::stdin().read_to_end(&mut pcm).unwrap();
    let mut e = Engine::new(rate);
    e.configure(&v, 0, &mut |_| {});
    let mut log = Vec::with_capacity(pcm.len() / 256);
    let t = std::time::Instant::now();
    for (i, b) in pcm.as_chunks::<4>().0.iter().enumerate() {
        e.push(f32::from_le_bytes(*b), &mut |m| match m {
            Midi::On(k, vel) => log.push((i, k, vel)),
            Midi::Off(k) => log.push((i, k, 0.)),
            _ => {}
        });
    }
    eprintln!(
        "{:.3}",
        t.elapsed().as_secs_f64() * 400. * rate / pcm.len() as f64
    );
    for (i, k, v) in log {
        println!("{:.6} {k} {v:.4}", i as f64 / rate)
    }
}
