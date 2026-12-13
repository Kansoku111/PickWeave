//! Comparisons through fresh instances of the actual VST3. Both halves of
//! each file use a shared gain. No post-editing of the detected notes.
use super::*;
use std::{f64::consts::TAU, fs};
const RATE: usize = 48000;
const SEQUENCE: [u8; 9] = [60, 64, 67, 69, 72, 67, 64, 62, 60];
fn string(x: &mut [f32], sec: f64, len: f64, key: u8, amp: f64) {
    let start = (sec * RATE as f64).round() as usize;
    let n = (len * RATE as f64).round() as usize;
    let freq = 440. * 2f64.powf((key as f64 - 69.) / 12.);
    for (i, sample) in x[start..start + n].iter_mut().enumerate() {
        let t = i as f64 / RATE as f64;
        let p = TAU * freq * t;
        let wave = p.sin()
            + 0.46 * (2. * p + 0.6).sin()
            + 0.36 * (3. * p + 1.).sin()
            + 0.14 * (4. * p + 0.1).sin()
            + 0.08 * (5. * p + 0.1).sin();
        *sample +=
            (amp * wave * (t * 1700.).min(1.) * (-2.5 * t).exp() * ((len - t) * 800.).min(1.))
                as f32;
    }
}

pub unsafe fn render(f: &ComPtr<IPluginFactory>, info: &PClassInfo) {
    let mut input = vec![0.; 5 * RATE];
    for (i, &key) in SEQUENCE.iter().enumerate() {
        let t = 0.2 + i as f64 * 0.46;
        let last = i == SEQUENCE.len() - 1;
        string(&mut input, t, if last { 0.65 } else { 0.26 }, key, 0.12);
        if !last {
            let amp = 0.12 * 10f64.powf(-[19., 22., 25., 18.][i % 4] / 20.);
            string(&mut input, t + 0.235, 0.145, [40, 45, 50, 55][i % 4], amp);
        }
    }
    let mut mix = Vec::new();
    for guard in [0., 0.62] {
        let (audio_out, ons) = process(f, info, &input, guard);
        println!("Guard {guard:.2}: {ons:?}");
        if guard > 0. {
            assert_eq!(ons, SEQUENCE);
        } else {
            assert!(ons.len() > SEQUENCE.len());
        }
        mix.extend(audio_out);
    }
    write_wav("work/PickWeave-Guard-0-vs-62.wav", mix);

    // The first half is the actual input, the second half the VST3 preview.
    let mut dry = vec![0.; 6 * RATE];
    let mut expected = Vec::new();
    for (i, open) in [50, 55, 59].into_iter().enumerate() {
        for j in 0..2 {
            let t = (2 * i + j) * RATE + RATE * 15 / 100;
            let picked = j == 0;
            string(&mut dry, t as f64 / RATE as f64, 0.22, open + 3, 0.12);
            expected.push(open + 3);
            if picked {
                expected.push(open);
            }
            // Match the first 100 ms RMS of both weak notes at -15 dB
            // relative to the fretted note, including the attack transient.
            let rms = |x: &[f32]| {
                (x[..RATE / 10].iter().map(|v| v * v).sum::<f32>() / (RATE / 10) as f32).sqrt()
            };
            let mut tail = vec![0.; RATE * 18 / 100];
            string(&mut tail, 0., 0.18, open, 1.);
            let mut seed = 4201u32;
            for (n, x) in tail.iter_mut().enumerate() {
                let secs = n as f32 / RATE as f32;
                if picked {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    *x += 0.85 * (seed as i32 as f32 / i32::MAX as f32) * (-secs / 0.002).exp();
                } else {
                    *x *= (secs / 0.028).min(1.);
                }
            }
            let level = rms(&dry[t..]) * 10f32.powf(-15. / 20.) / rms(&tail);
            for (y, x) in dry[t + RATE * 218 / 1000..].iter_mut().zip(tail) {
                *y += level * x;
            }
        }
    }
    let (preview, events) = process(f, info, &dry, 0.62);
    println!("Paired open strings: {events:?}");
    assert_eq!(events, expected);
    dry.extend(preview);
    write_wav("work/PickWeave-Weak-vs-Leak.wav", dry);
}

unsafe fn process(
    f: &ComPtr<IPluginFactory>,
    info: &PClassInfo,
    input: &[f32],
    guard: f64,
) -> (Vec<f32>, Vec<u8>) {
    let mut o = ptr::null_mut();
    assert_eq!(
        f.createInstance(info.cid.as_ptr(), IComponent_iid.as_ptr(), &mut o),
        kResultOk
    );
    let component = ComPtr::<IComponent>::from_raw(o.cast()).unwrap();
    assert_eq!(component.initialize(ptr::null_mut()), kResultOk);
    let audio = component.cast::<IAudioProcessor>().unwrap();
    let ctl = component.cast::<IEditController>().unwrap();
    assert_eq!(ctl.setParamNormalized(PARAMS[GUARD].id, guard), kResultOk);
    let mut setup = ProcessSetup {
        processMode: 0,
        symbolicSampleSize: 0,
        maxSamplesPerBlock: 128,
        sampleRate: RATE as f64,
    };
    let mut a = SpeakerArr::kMono;
    let mut b = a;
    assert_eq!(audio.setBusArrangements(&mut a, 1, &mut b, 1), kResultOk);
    assert_eq!(audio.setupProcessing(&mut setup), kResultOk);
    assert_eq!(component.setActive(1), kResultOk);
    assert_eq!(audio.setProcessing(1), kResultOk);
    let events = ComWrapper::new(Events {
        list: RefCell::new(Vec::with_capacity(32)),
        capacity: Cell::new(32),
    });
    let el = events.to_com_ptr::<IEventList>().unwrap();
    let mut ons = Vec::new();
    let mut audio_out = input.to_owned();
    for block in audio_out.chunks_mut(128) {
        let mut mono = block.as_mut_ptr();
        let mut source = AudioBusBuffers {
            numChannels: 1,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: &mut mono,
            },
        };
        let mut dest = source;
        let mut data: ProcessData = std::mem::zeroed();
        data.inputs = &mut source;
        data.outputs = &mut dest;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.numSamples = block.len() as i32;
        data.outputEvents = el.as_ptr();
        events.list.borrow_mut().clear();
        assert_eq!(audio.process(&mut data), kResultOk);
        for event in events.list.borrow().iter() {
            if event.r#type == Event_::EventTypes_::kNoteOnEvent as u16 {
                ons.push(event.__field0.noteOn.pitch as u8);
            }
        }
    }
    assert_eq!(audio.setProcessing(0), kResultOk);
    assert_eq!(component.setActive(0), kResultOk);
    assert_eq!(component.terminate(), kResultOk);
    assert!(audio_out.iter().all(|f| f.is_finite() && f.abs() < 1.));
    assert!(audio_out.iter().any(|f| f.abs() > 0.01));
    (audio_out, ons)
}

fn write_wav(file: &str, mix: Vec<f32>) {
    let peak = mix.iter().map(|v| v.abs()).fold(0., f32::max);
    let size = (mix.len() * 2) as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    for v in mix {
        wav.extend(((v * 24576. / peak).round() as i16).to_le_bytes());
    }
    fs::create_dir_all("work").unwrap();
    fs::write(file, wav).unwrap();
}
