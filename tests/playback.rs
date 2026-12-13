use pickweave::{
    engine::{Engine, Midi},
    params::*,
    spectrum::hz,
};
fn phrase(events: &[(f32, f32, i32, f32)], sr: usize, v: Values) -> Vec<(usize, Midi)> {
    let mut e = Engine::new(sr as f64);
    e.configure(&v, 0, &mut |_| {});
    let mut out = vec![];
    for i in 0..sr * 2 {
        let x = events
            .iter()
            .map(|&(start, dur, key, amp)| {
                let t = i as f32 / sr as f32 - start;
                if !(0.0..dur).contains(&t) {
                    return 0.;
                }
                let p = std::f32::consts::TAU * hz(key as f32) * t;
                amp * (p.sin()
                    + 0.55 * (2. * p + 0.5).sin()
                    + 0.4 * (3. * p).sin()
                    + 0.21 * (4. * p + 1.).sin()
                    + 0.18 * (5. * p).sin())
                    * (t * 1500.).min(1.)
                    * ((dur - t) * 300.).min(1.)
                    * (-t * 2.).exp()
            })
            .sum();
        e.push(x, &mut |m| {
            if matches!(m, Midi::On(..) | Midi::Off(..)) {
                out.push((i * 1000 / sr, m))
            }
        });
    }
    out
}
fn played(events: &[(usize, Midi)]) -> Vec<u8> {
    events
        .iter()
        .filter_map(|(_, m)| match m {
            Midi::On(k, _) => Some(*k),
            _ => None,
        })
        .collect()
}
#[test]
fn mute_leakage_does_not_replace_the_deliberate_soft_attack() {
    let mut v = defaults();
    for mode in 0..3 {
        v[MODE] = mode as f32;
        let a = phrase(
            &[
                (0., 0.25, 60, 0.15),
                (0.22, 0.09, 64, 0.012),
                (0.3, 0.25, 62, 0.12),
                (0.6, 0.28, 64, 0.16),
                (0.87, 0.18, 45, 0.014),
                (1.2, 0.24, 60, 0.024),
            ],
            48000,
            v,
        );
        assert_eq!(played(&a), [60, 62, 64, 60], "{mode} {a:?}");
        assert_eq!(a.len(), 8);
    }
}
#[test]
fn chords_vs_sax_priority() {
    let mut v = defaults();
    for mode in 0..3 {
        v[MODE] = mode as f32;
        let b = phrase(
            &[
                (0., 0.7, 48, 0.13),
                (0., 0.7, 52, 0.12),
                (0., 0.7, 55, 0.16),
            ],
            48000,
            v,
        );
        let mut keys = played(&b);
        keys.sort_unstable();
        if mode == 1 {
            assert_eq!(keys.len(), 1, "{b:?}");
        } else {
            assert_eq!(keys, [48, 52, 55]);
        }
        assert_eq!(b.len(), 2 * keys.len());
    }
}
#[test]
fn repick_and_dynamics() {
    let a = phrase(
        &[
            (0., 0.15, 72, 0.15),
            (0.17, 0.15, 72, 0.02),
            (0.34, 0.15, 72, 0.14),
        ],
        48000,
        defaults(),
    );
    assert_eq!(played(&a), [72, 72, 72], "{a:?}");
    assert!(matches!((a[0].1,a[2].1),(Midi::On(_,x),Midi::On(_,y)) if x>y));
}
#[test]
fn across_the_fretboard() {
    for key in 40..=84 {
        let a = phrase(&[(0., 0.32, key, 0.1)], 44100, defaults());
        assert_eq!(played(&a), [key as u8]);
        assert!(a[0].0 <= 45, "{key} {a:?}");
        assert_eq!(a[1].1, Midi::Off(key as u8));
        assert_eq!(a.len(), 2);
    }
}
#[test]
fn rates_and_silence() {
    for sr in [32000, 44100, 48000, 88200, 96000, 192000] {
        let a = phrase(&[(0.05, 0.31, 55, 0.1)], sr, defaults());
        assert_eq!(played(&a), [55], "{sr} {a:?}");
        assert_eq!(a.len(), 2);
        assert!((55..=95).contains(&a[0].0));
    }
    let a = phrase(&[(0., 0.36, 64, 0.0005)], 48000, defaults());
    assert!(a.is_empty());
}
#[test]
fn profile_matches_noise_and_rejects_silence() {
    use pickweave::{learn::*, spectrum::*};
    let mut blank = Learner::default();
    let mut ok = Learner::default();
    let mut est = [Estimate::default(); KEYS];
    est[4] = Estimate {
        present: 0.99,
        played: 0.3,
        level: 0.007,
        ..Estimate::default()
    };
    for i in 0..HOPS {
        let fail = blank.feed(0.);
        let word = ok.feed(if i < 1000 { 0.006 } else { 0.16 });
        ok.observe(&est);
        if i == HOPS - 1 {
            assert_eq!(fail, Some(0));
            let saved = word.unwrap();
            assert_eq!(saved >> 16, 1);
            let (gate, reference) = profile(saved);
            assert!((-46. ..-32.).contains(&gate));
            assert!((-20. ..-12.).contains(&reference));
        } else {
            assert!(word.is_none() && fail.is_none());
        }
    }
}
#[test]
fn continuous_bend_is_not_a_piano_scale() {
    use std::f32::consts::TAU;
    for mode in [0., 1.] {
        for note in [45, 57, 69] {
            let mut v = defaults();
            v[MODE] = mode;
            let mut engine = Engine::new(48000.);
            engine.configure(&v, 0, &mut |_| {});
            let mut events = vec![];
            let mut phase = 0.;
            let mut high = 0;
            for i in 0..72000 {
                let t = i as f32 / 48000.;
                let shift = 2. * ((t - 0.1) / 0.26).min((0.8 - t) / 0.25).clamp(0., 1.);
                phase += TAU * hz(note as f32 + shift) / 48000.;
                let x = if t < 1. {
                    0.16 * (-t).exp()
                        * (phase.sin()
                            + 0.6 * (phase * 2.).sin()
                            + 0.3 * (phase * 3. + 1.).sin()
                            + 0.26 * (phase * 4.).sin()
                            + 0.1 * (phase * 6.).sin())
                } else {
                    0.
                };
                engine.push(x, &mut |e| match e {
                    Midi::On(k, _) => events.push(k),
                    Midi::Bend(b) => high = high.max(b),
                    _ => {}
                });
            }
            assert_eq!(events, [note], "mode {mode}");
            assert_eq!(engine.active_notes(), 0);
            if mode == 1. {
                assert!(high > 15000, "{note}: {high}");
            } else {
                assert_eq!(high, 0);
            }
        }
    }
}
#[test]
fn noise_invalid_input_and_reset_are_safe() {
    let mut e = Engine::new(48000.);
    let mut state = 42u32;
    for i in 0..96000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = match i % 2000 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            _ => state as i32 as f32 * 1e-11,
        };
        e.push(x, &mut |event| panic!("broadband noise: {event:?}"));
    }
    assert!(e.level.is_finite());
    for i in 0..16000 {
        e.push(
            (i as f32 * std::f32::consts::TAU * 440. / 48000.).sin() * 0.1,
            &mut |_| {},
        );
    }
    let mut offs = vec![];
    e.reset(&mut |event| offs.push(event));
    assert_eq!(offs, [Midi::Off(69)]);
    assert_eq!(e.active_notes(), 0);
}

#[test]
fn note_on_timing_on_isolated_picks() {
    let mut times = Vec::new();
    for note in 40..=84 {
        let v = phrase(&[(0.0, 0.25, note, 0.1)], 48000, defaults());
        assert_eq!(played(&v), [note as u8]);
        times.push(v[0].0 + 1);
    }
    times.sort_unstable();
    println!(
        "48k, synthetic, onset in ms: min {}, median {}, max {}",
        times[0], times[22], times[44]
    );
}

#[test]
fn fast_repicks_without_a_silent_hop_and_semitone_steps() {
    let v = defaults();
    for h in [6, 10, 14] {
        let events: Vec<_> = (0..h)
            .map(|i| (0.1 + i as f32 / h as f32, 1. / h as f32, 57, 0.1))
            .collect();
        let a = phrase(&events, 48000, v);
        assert_eq!(played(&a), vec![57; h], "{h}: {a:?}");
        assert_eq!(a.len(), 2 * h);
    }
    let events: Vec<_> = (0..6)
        .map(|i| (0.1 + i as f32 * 0.17, 0.17, 50 + i, 0.1))
        .collect();
    for mode in [0., 1.] {
        let mut settings = v;
        settings[MODE] = mode;
        let a = phrase(&events, 48000, settings);
        assert_eq!(played(&a), [50, 51, 52, 53, 54, 55], "{a:?}");
        if mode == 1. {
            let mut held = None;
            for (_, event) in a {
                match event {
                    Midi::On(k, _) => assert!(held.replace(k).is_none()),
                    Midi::Off(k) => assert_eq!(held.take(), Some(k)),
                    _ => {}
                }
            }
            assert_eq!(held, None);
        }
    }
}

#[test]
fn matched_open_strings_with_and_without_pick() {
    use std::f32::consts::TAU;
    let mut plucked = 0;
    let mut leak = 0;
    for key in [40, 45, 50, 55, 59, 64] {
        for noisy in [false, true] {
            let mut e = Engine::new(48000.);
            let mut keys = vec![];
            let mut random = 42u32;
            for n in 0..36000 {
                let t = n as f32 / 48000. - 0.1;
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                let voice = |key: i32, t: f32, rise: f32, amp: f32| {
                    let a = t * TAU * hz(key as f32);
                    let wave = a.sin()
                        + 0.56 * (a * 2. + 0.7).sin()
                        + 0.4 * (a * 3.).sin()
                        + 0.19 * (a * 4.).sin();
                    amp * wave
                        * (t / rise).clamp(0., 1.)
                        * ((0.22 - t) / 0.003).clamp(0., 1.)
                        * (-t * 2.).exp()
                };
                let t2 = t - 0.218;
                let mut x = voice(key + 3, t, 0.001, 0.12)
                    + voice(key, t2, if noisy { 0.001 } else { 0.03 }, 0.015);
                if noisy && t2 >= 0. {
                    x += random as i32 as f32 * (0.014 / i32::MAX as f32) * (-t2 / 0.002).exp();
                }
                e.push(x, &mut |m| {
                    if let Midi::On(k, _) = m {
                        keys.push(k as i32)
                    }
                });
            }
            assert_eq!(keys[0], key + 3);
            if keys.contains(&key) {
                if noisy {
                    plucked += 1
                } else {
                    leak += 1
                }
            }
        }
    }
    assert!(plucked >= 5 && leak <= 1, "played {plucked}, leak {leak}");
}

#[test]
fn hum_and_vibrato_do_not_retrigger() {
    use std::f32::consts::TAU;
    for hum in [50., 60.] {
        let mut engine = Engine::new(48000.);
        let mut phase = 0.;
        let mut notes = vec![];
        for i in 0..96000 {
            let t = i as f32 / 48000.;
            let h = TAU * hum * t;
            let mut x = 0.01 * (h.sin() + 0.3 * (2. * h).sin() + 0.13 * (3. * h).sin());
            phase += TAU * hz(60. + 0.3 * (TAU * 6. * t).sin()) / 48000.;
            if (0.3..1.6).contains(&t) {
                x += 0.08 * (phase.sin() + 0.6 * (phase * 2.).sin() + 0.4 * (phase * 3.).sin());
            }
            engine.push(x, &mut |event| match event {
                Midi::On(k, _) => {
                    assert!((0.3..0.36).contains(&t));
                    notes.push(k);
                }
                Midi::Off(k) => notes.push(k),
                _ => {}
            });
        }
        assert_eq!(notes, [60, 60]);
    }
}
