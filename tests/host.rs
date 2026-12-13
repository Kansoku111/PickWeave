//! Exercise the VST3 interfaces with in-place audio and a fixed capacity MIDI bus.
//! The ignored test loads the actual built Windows bundle, without installing it.
#[cfg(windows)]
#[path = "support/comparison.rs"]
mod comparison;
#[path = "support/heap.rs"]
mod heap;
use pickweave::{params::*, Plugin};
use std::{
    cell::{Cell, RefCell},
    ptr,
    sync::atomic::Ordering,
};
use vst3::{
    Class, ComPtr, ComWrapper,
    Steinberg::{Vst::*, *},
};

struct Events {
    list: RefCell<Vec<Event>>,
    capacity: Cell<usize>,
}
impl Class for Events {
    type Interfaces = (IEventList,);
}
impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> i32 {
        self.list.borrow().len() as i32
    }
    unsafe fn getEvent(&self, i: i32, e: *mut Event) -> i32 {
        if let Some(v) = self.list.borrow().get(i as usize) {
            *e = *v;
            kResultOk
        } else {
            kResultFalse
        }
    }
    unsafe fn addEvent(&self, e: *mut Event) -> i32 {
        let mut a = self.list.borrow_mut();
        if a.len() >= self.capacity.get() {
            return kResultFalse;
        }
        a.push(*e);
        kResultOk
    }
}
unsafe fn run(
    plugin: ComPtr<IComponent>,
    sax: bool,
    monitor: usize,
    rate: usize,
    block: usize,
    stereo: bool,
) {
    assert_eq!(plugin.initialize(ptr::null_mut()), kResultOk);
    let audio = plugin.cast::<IAudioProcessor>().unwrap();
    let ctl = plugin.cast::<IEditController>().unwrap();
    assert_eq!(plugin.getBusCount(1, 1), 1);
    assert_eq!(plugin.getBusCount(1, 0), 0);
    let mut bi: BusInfo = std::mem::zeroed();
    assert_eq!(plugin.getBusInfo(0, 0, 0, &mut bi), kResultOk);
    assert_eq!(
        bi.busType as BusTypes,
        if pickweave::SIDECHAIN {
            BusTypes_::kAux
        } else {
            BusTypes_::kMain
        }
    );
    assert_eq!(
        bi.flags & BusInfo_::BusFlags_::kDefaultActive as u32 != 0,
        !pickweave::SIDECHAIN
    );
    if pickweave::SIDECHAIN {
        assert_eq!(plugin.activateBus(0, 0, 0, 1), kResultOk);
    }
    assert_eq!(
        ctl.setParamNormalized(PARAMS[OUTPUT].id, monitor as f64 / 2.),
        kResultOk
    );
    assert_eq!(
        ctl.setParamNormalized(PARAMS[MODE].id, if sax { 0.5 } else { 0. }),
        kResultOk
    );
    let (mut arr, channels) = if stereo {
        (SpeakerArr::kStereo, 2)
    } else {
        (SpeakerArr::kMono, 1)
    };
    let mut arr_out = if pickweave::SIDECHAIN {
        SpeakerArr::kStereo
    } else {
        arr
    };
    assert_eq!(
        audio.setBusArrangements(&mut arr, 1, &mut arr_out, 1),
        kResultOk
    );
    let mut setup = ProcessSetup {
        processMode: 0,
        symbolicSampleSize: 0,
        maxSamplesPerBlock: block as i32,
        sampleRate: rate as f64,
    };
    assert_eq!(audio.setupProcessing(&mut setup), kResultOk);
    assert_eq!(plugin.setActive(1), kResultOk);
    assert_eq!(audio.setProcessing(1), kResultOk);
    let events = ComWrapper::new(Events {
        list: RefCell::new(Vec::with_capacity(32)),
        capacity: Cell::new(32),
    });
    let el = events.to_com_ptr::<IEventList>().unwrap();
    let mut buf = vec![0f32; block];
    let mut right = buf.clone();
    let mut ch = [buf.as_mut_ptr(), right.as_mut_ptr()];
    let mut input = AudioBusBuffers {
        numChannels: channels,
        silenceFlags: 0,
        __field0: AudioBusBuffers__type0 {
            channelBuffers32: ch.as_mut_ptr(),
        },
    };
    let mut output = input;
    if pickweave::SIDECHAIN {
        output.numChannels = 2;
    }
    let mut check_arr = 0;
    assert_eq!(audio.getBusArrangement(1, 0, &mut check_arr), kResultOk);
    assert_eq!(check_arr, arr_out);
    let mut data: ProcessData = std::mem::zeroed();
    data.inputs = &mut input;
    data.outputs = &mut output;
    data.numInputs = 1;
    data.numOutputs = 1;
    data.outputEvents = el.as_ptr();
    let mut seen = vec![];
    let mut breath = false;
    let mut centered = true;
    let mut bent = false;
    let mut peak = 0f32;
    let mut start = 0;
    let mut failed_off = false;
    let mut retry = false;
    let mut bypass = false;
    while start < rate {
        let n = block.min(rate - start);
        for i in 0..n {
            let t = (i + start) as f32 / rate as f32;
            let p = t * std::f32::consts::TAU * if sax { 445. } else { 440. };
            let v = if t < 0.35 {
                0.11 * (p.sin() + 0.6 * (p * 2.).sin() + 0.22 * (p * 3.).sin())
            } else {
                0.
            };
            buf[i] = v;
            right[i] = if stereo { v } else { 0. };
        }
        let first = buf[0];
        data.numSamples = n as i32;
        if start >= rate / 5 && !bypass {
            assert_eq!(ctl.setParamNormalized(BYPASS_ID, 1.), kResultOk);
            bypass = true;
            events.capacity.set(0);
            failed_off = true;
        } else if failed_off {
            events.capacity.set(32);
            failed_off = false;
            retry = true;
        }
        events.list.borrow_mut().clear();
        heap::WATCHED.with(|x| x.set(true));
        let result = audio.process(&mut data);
        heap::WATCHED.with(|x| x.set(false));
        assert_eq!(result, kResultOk);
        for e in events.list.borrow().iter() {
            assert!((0..data.numSamples).contains(&e.sampleOffset));
            assert_eq!(e.busIndex, 0);
            match e.r#type as Event_::EventTypes {
                Event_::EventTypes_::kNoteOnEvent => {
                    let note = e.__field0.noteOn;
                    assert_eq!(note.pitch, 69);
                    assert!((0.01..=1.).contains(&note.velocity));
                    seen.push((true, start + e.sampleOffset as usize))
                }
                Event_::EventTypes_::kNoteOffEvent => {
                    assert!(retry);
                    assert_eq!(e.__field0.noteOff.pitch, 69);
                    assert_eq!(e.sampleOffset, 0);
                    seen.push((false, start))
                }
                Event_::EventTypes_::kLegacyMIDICCOutEvent => {
                    let cc = e.__field0.midiCCOut;
                    assert!(sax);
                    if cc.controlNumber == 2 {
                        breath |= cc.value > 0;
                    } else {
                        assert_eq!(cc.controlNumber, ControllerNumbers_::kPitchBend as u8);
                        centered = cc.value == 0 && cc.value2 == 64;
                        bent |= !centered;
                    }
                }
                _ => panic!("unexpected event"),
            }
        }
        if !bypass && monitor == 1 {
            assert!(buf[..n].iter().all(|&x| x == 0.));
        }
        if monitor == 2 || (start as f32 / rate as f32 > 0.25) {
            assert_eq!(buf[0], first);
        }
        for i in 0..n {
            assert!(buf[i].is_finite() && buf[i].abs() < 1.);
            if stereo || pickweave::SIDECHAIN {
                assert_eq!(buf[i], right[i]);
            }
            if !bypass {
                peak = peak.max(buf[i].abs())
            }
        }
        start += n;
    }
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].0 && !seen[1].0);
    assert!(seen[0].1 < rate / 18);
    assert!(centered && breath == sax && bent == sax);
    if monitor == 0 {
        assert!(peak > 0.01);
    }
    assert_eq!(audio.setProcessing(0), kResultOk);
    assert_eq!(plugin.setActive(0), kResultOk);
    assert_eq!(plugin.terminate(), kResultOk);
}
#[test]
fn event_output_bypass_retry_and_heap_safety() {
    for args in [
        (false, 0, 44100, 1, false),
        (true, 1, 48000, 64, true),
        (false, 2, 96000, 517, true),
        (true, 0, 48000, 128, false),
    ] {
        let (sax, monitor, sr, block, stereo) = args;
        let plugin = ComWrapper::new(Plugin::new())
            .to_com_ptr::<IComponent>()
            .unwrap();
        unsafe {
            run(plugin, sax, monitor, sr, block, stereo);
        }
    }
    assert_eq!(
        heap::CALLS.load(Ordering::Relaxed),
        0,
        "heap activity in process()"
    );
}

#[test]
#[ignore = "Requires the built Windows VST3. Run after tools/build.ps1."]
#[cfg(windows)]
fn load_bundle() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{Foundation::FreeLibrary, System::LibraryLoader::*};
    let path = std::path::Path::new(if pickweave::SIDECHAIN {
        "target/bundle/PickWeaveSC.vst3/Contents/x86_64-win/PickWeaveSC.vst3"
    } else {
        "target/bundle/PickWeave.vst3/Contents/x86_64-win/PickWeave.vst3"
    })
    .canonicalize()
    .unwrap();
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let module = LoadLibraryW(path.as_ptr());
        assert!(!module.is_null());
        let init: unsafe extern "system" fn() -> bool =
            std::mem::transmute(GetProcAddress(module, c"InitDll".as_ptr().cast()).unwrap());
        let exit: unsafe extern "system" fn() -> bool =
            std::mem::transmute(GetProcAddress(module, c"ExitDll".as_ptr().cast()).unwrap());
        let factory: unsafe extern "system" fn() -> *mut IPluginFactory = std::mem::transmute(
            GetProcAddress(module, c"GetPluginFactory".as_ptr().cast()).unwrap(),
        );
        assert!(init());
        let f = ComPtr::from_raw(factory()).unwrap();
        let mut info: PClassInfo = std::mem::zeroed();
        assert_eq!(f.getClassInfo(0, &mut info), kResultOk);
        assert_eq!(info.cid, pickweave::class_id());
        if !pickweave::SIDECHAIN {
            comparison::render(&f, &info);
        }
        for sax in [false, true] {
            let mut o = ptr::null_mut();
            assert_eq!(
                f.createInstance(info.cid.as_ptr(), IComponent_iid.as_ptr(), &mut o),
                kResultOk
            );
            let component = ComPtr::<IComponent>::from_raw(o.cast()).unwrap();
            run(component, sax, sax as usize, 48000, 64, sax);
        }
        let mut o = ptr::null_mut();
        assert_eq!(
            f.createInstance(info.cid.as_ptr(), IComponent_iid.as_ptr(), &mut o),
            kResultOk
        );
        let component = ComPtr::<IComponent>::from_raw(o.cast()).unwrap();
        assert_eq!(component.initialize(ptr::null_mut()), kResultOk);
        attach_twice(&component.cast::<IEditController>().unwrap());
        assert_eq!(component.terminate(), kResultOk);
        drop(component);
        drop(f);
        assert!(exit());
        assert_ne!(FreeLibrary(module), 0);
    }
}

#[cfg(windows)]
unsafe fn attach_twice(ctl: &ComPtr<IEditController>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let parent = CreateWindowExW(
        0,
        windows_sys::core::w!("STATIC"),
        ptr::null(),
        WS_POPUP,
        0,
        0,
        1209,
        663,
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null(),
    );
    assert!(!parent.is_null());
    let view = ComPtr::from_raw(ctl.createView(c"editor".as_ptr())).unwrap();
    for _ in 0..2 {
        assert_eq!(view.attached(parent, c"HWND".as_ptr()), kResultOk);
        let mut bounds = ViewRect {
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        };
        assert_eq!(view.getSize(&mut bounds), kResultOk);
        assert_eq!((bounds.right, bounds.bottom), (806, 442));
        let child = GetWindow(parent, GW_CHILD);
        assert!(!child.is_null());
        let lparam = 161 | (94 << 16);
        SendMessageW(child, WM_LBUTTONDOWN, 1, lparam);
        SendMessageW(child, WM_LBUTTONUP, 0, lparam);
        assert_eq!(ctl.getParamNormalized(PARAMS[MODE].id), 0.5);
        assert_eq!(view.removed(), kResultOk);
        assert_eq!(IsWindow(child), 0);
    }
    drop(view);
    assert_ne!(DestroyWindow(parent), 0);
}
