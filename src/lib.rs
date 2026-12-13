//! The plug-in (one object for processor and edit controller).
//! Built on the MIT/Apache "vst3" bindings; no GPL code.
#![allow(non_snake_case)]

use std::cell::UnsafeCell;
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::{ptr, slice};

pub mod editor;
pub mod engine;
mod fretboard;
mod gesture;
pub mod learn;
mod midi;
pub mod params;
mod preview;
pub mod shared;
pub mod spectrum;
pub mod state;

use engine::Engine;
use params::*;
use preview::Preview;
use shared::Shared;
use vst3::{uid, Class, ComRef, ComWrapper, Steinberg::Vst::*, Steinberg::*};

pub const TITLE: &str = "PickWeave";
// Optional instrument build: separate VST3 class, binary and bus contract.
pub const SIDECHAIN: bool = cfg!(feature = "sidechain");
pub const NAME: &str = if SIDECHAIN {
    "Rust PickWeave SC"
} else {
    "Rust PickWeave Guitar MIDI"
};
pub const CID: [u32; 4] = if SIDECHAIN {
    [0xB657C103, 0xBCAD43DD, 0xBE12CF70, 0x9F8D57F1]
} else {
    [0xC2748D63, 0xF4054BA9, 0x90C71A5E, 0xCE57E961]
};
const VENDOR: &str = "Plugin Research Lab";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// the parameters and the bypass switch
const NUM_HOST_PARAMS: usize = NUM_PARAMS + 1;
// Match the VST3 validator's stress rates; analysis is designed for 32-192 kHz.
const SR_MIN: f64 = 1000.0;
const SR_MAX: f64 = 1_600_000.0;

pub fn class_id() -> TUID {
    let [a, b, c, d] = CID;
    uid(a, b, c, d)
}

fn copy_cstring(src: &str, dst: &mut [c_char]) {
    let c = CString::new(src).unwrap_or_default();
    let b = c.as_bytes_with_nul();
    for (s, d) in b.iter().zip(dst.iter_mut()) {
        *d = *s as c_char;
    }
    if b.len() > dst.len() {
        if let Some(last) = dst.last_mut() {
            *last = 0;
        }
    }
}

fn copy_wstring(src: &str, dst: &mut [TChar]) {
    let mut n = 0;
    for (s, d) in src.encode_utf16().zip(dst.iter_mut()) {
        *d = s as TChar;
        n += 1;
    }
    if n < dst.len() {
        dst[n] = 0;
    } else if let Some(l) = dst.last_mut() {
        *l = 0;
    }
}

unsafe fn read_wstring(s: *const TChar) -> String {
    if s.is_null() {
        return String::new();
    }
    let mut n = 0;
    while n < 128 && *s.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(slice::from_raw_parts(s, n))
}

/// Everything only the processing calls touch (the host serialises them).
struct Audio {
    engine: Engine,
    sample_rate: f64,
    prepared: bool,
    cold: bool,
    preview: Preview,
    port: midi::Port,
    dry: f32,
    wet: f32,
    was_bypassed: bool,
    playing: bool,
}

pub struct Plugin {
    shared: Arc<Shared>,
    audio: UnsafeCell<Audio>,
    input_active: AtomicBool,
    output_active: AtomicBool,
    events_active: AtomicBool,
    channels: std::sync::atomic::AtomicUsize,
    output_channels: std::sync::atomic::AtomicUsize,
}

// Only the host's processing calls touch "audio".
unsafe impl Send for Plugin {}
unsafe impl Sync for Plugin {}

impl Class for Plugin {
    type Interfaces = (
        IComponent,
        IAudioProcessor,
        IProcessContextRequirements,
        IEditController,
    );
}

impl Plugin {
    pub fn new() -> Self {
        Plugin {
            shared: Arc::new(Shared::new()),
            // Preserve the default-active path for hosts that never call activateBus.
            input_active: AtomicBool::new(!SIDECHAIN),
            output_active: AtomicBool::new(true),
            events_active: AtomicBool::new(true),
            channels: 2.into(),
            output_channels: 2.into(),
            audio: UnsafeCell::new(Audio {
                engine: Engine::new(44100.),
                sample_rate: 44100.,
                prepared: false,
                cold: true,
                preview: Preview::new(44100.),
                port: midi::Port::default(),
                dry: 0.,
                wet: 0.,
                was_bypassed: false,
                playing: false,
            }),
        }
    }

    unsafe fn read_state(&self, stream: *mut IBStream) -> tresult {
        let Some(s) = ComRef::from_raw(stream) else {
            return kInvalidArgument;
        };
        let mut data = [0u8; state::MAX_STATE];
        let mut tail = data.as_mut_slice();
        while !tail.is_empty() {
            let mut got = 0;
            let result = s.read(tail.as_mut_ptr().cast(), tail.len() as i32, &mut got);
            if result != kResultOk || got <= 0 || got as usize > tail.len() {
                return kResultFalse;
            }
            tail = &mut tail[got as usize..];
        }
        let Some(loaded) = state::decode(&data) else {
            return kResultFalse;
        };
        self.shared.apply(&loaded);
        kResultOk
    }
}

impl Default for Plugin {
    fn default() -> Self {
        Self::new()
    }
}

impl IPluginBaseTrait for Plugin {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        if let Ok(mut h) = self.shared.handler.lock() {
            *h = None;
        }
        kResultOk
    }
}

impl IComponentTrait for Plugin {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        // one object serves both roles
        kNotImplemented
    }
    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }
    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> i32 {
        let supported = dir as BusDirections == BusDirections_::kInput
            || dir as BusDirections == BusDirections_::kOutput;
        i32::from(
            supported
                && (media as MediaTypes == MediaTypes_::kAudio
                    || (media as MediaTypes == MediaTypes_::kEvent
                        && dir as BusDirections == BusDirections_::kOutput)),
        )
    }
    unsafe fn getBusInfo(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: i32,
        bus: *mut BusInfo,
    ) -> tresult {
        if bus.is_null() || self.getBusCount(media, dir) != 1 || index != 0 {
            return kInvalidArgument;
        }
        let midi = media as MediaTypes == MediaTypes_::kEvent;
        let input = dir as BusDirections == BusDirections_::kInput;
        let aux = SIDECHAIN && input && !midi;
        let name = if aux {
            "Guitar Sidechain"
        } else if midi {
            "MIDI Out"
        } else if dir as BusDirections == BusDirections_::kInput {
            "Input"
        } else {
            "Output"
        };
        let b = &mut *bus;
        b.mediaType = media;
        b.direction = dir;
        b.channelCount = if midi {
            1
        } else if !input {
            self.output_channels.load(Ordering::Relaxed) as i32
        } else {
            self.channels.load(Ordering::Relaxed) as i32
        };
        copy_wstring(name, &mut b.name);
        b.busType = if aux {
            BusTypes_::kAux
        } else {
            BusTypes_::kMain
        } as BusType;
        b.flags = if aux {
            0
        } else {
            BusInfo_::BusFlags_::kDefaultActive as u32
        };
        kResultOk
    }
    unsafe fn getRoutingInfo(&self, _i: *mut RoutingInfo, _o: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }
    unsafe fn activateBus(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: i32,
        state: TBool,
    ) -> tresult {
        if media as MediaTypes == MediaTypes_::kEvent
            && dir as BusDirections == BusDirections_::kOutput
            && index == 0
        {
            self.events_active.store(state != 0, Ordering::Release);
            return kResultOk;
        }
        if media as MediaTypes != MediaTypes_::kAudio || index != 0 {
            return kInvalidArgument;
        }
        let flag = match dir as BusDirections {
            BusDirections_::kInput => &self.input_active,
            BusDirections_::kOutput => &self.output_active,
            _ => return kInvalidArgument,
        };
        flag.store(state != 0, Ordering::Relaxed);
        kResultOk
    }
    unsafe fn setActive(&self, state: TBool) -> tresult {
        let a = &mut *self.audio.get();
        a.prepared = state != 0;
        a.cold = true;
        if a.prepared {
            a.engine = Engine::new(a.sample_rate);
            a.preview = Preview::new(a.sample_rate as f32);
            a.dry = 0.;
            a.wet = 0.;
            self.shared.reset.store(true, Ordering::Release);
        } else {
            self.shared.notes.store(0, Ordering::Relaxed);
            self.shared.meter.store(0, Ordering::Relaxed);
            self.shared.learn_progress.store(0, Ordering::Relaxed);
        }
        kResultOk
    }
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        self.read_state(state)
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(s) = ComRef::from_raw(state) else {
            return kInvalidArgument;
        };
        let mut buf = self.shared.save();
        let mut written = 0;
        let r = s.write(
            buf.as_mut_ptr() as *mut c_void,
            buf.len() as i32,
            &mut written,
        );
        if r == kResultOk && written as usize == buf.len() {
            kResultOk
        } else {
            kResultFalse
        }
    }
}

fn channels_of(arr: SpeakerArrangement) -> Option<usize> {
    if arr == SpeakerArr::kMono {
        Some(1)
    } else if arr == SpeakerArr::kStereo {
        Some(2)
    } else {
        None
    }
}

impl IAudioProcessorTrait for Plugin {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: i32,
        outputs: *mut SpeakerArrangement,
        num_outs: i32,
    ) -> tresult {
        if num_ins != 1 || num_outs != 1 || inputs.is_null() || outputs.is_null() {
            return kResultFalse;
        }
        let (Some(i), Some(o)) = (channels_of(*inputs), channels_of(*outputs)) else {
            return kResultFalse;
        };
        if i != o && !(SIDECHAIN && i == 1 && o == 2) {
            return kResultFalse;
        }
        self.channels.store(i, Ordering::Relaxed);
        self.output_channels.store(o, Ordering::Relaxed);
        kResultTrue
    }
    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: i32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        if arr.is_null() || index != 0 {
            return kInvalidArgument;
        }
        let channels = match dir as BusDirections {
            BusDirections_::kInput => &self.channels,
            BusDirections_::kOutput => &self.output_channels,
            _ => return kInvalidArgument,
        };
        *arr = if channels.load(Ordering::Relaxed) == 1 {
            SpeakerArr::kMono
        } else {
            SpeakerArr::kStereo
        };
        kResultOk
    }
    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 {
            kResultTrue
        } else {
            kResultFalse
        }
    }
    unsafe fn getLatencySamples(&self) -> u32 {
        0
    }
    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        if setup.is_null() {
            return kInvalidArgument;
        }
        let s = &*setup;
        if s.symbolicSampleSize as SymbolicSampleSizes != SymbolicSampleSizes_::kSample32 {
            return kResultFalse;
        }
        if !(s.sampleRate.is_finite() && (SR_MIN..=SR_MAX).contains(&s.sampleRate)) {
            return kResultFalse;
        }
        let a = &mut *self.audio.get();
        a.sample_rate = s.sampleRate;
        a.prepared = false;
        self.shared.set_sample_rate(s.sampleRate);
        kResultOk
    }
    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        if state == 0 {
            self.shared.reset.store(true, Ordering::Release);
        }
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        if data.is_null() {
            return kInvalidArgument;
        }
        let d = &*data;
        // automation: the last point of each parameter applies from the start of the block
        // (monitor changes are crossfaded; gate decisions happen on 5 ms hops)
        if let Some(pc) = ComRef::from_raw(d.inputParameterChanges) {
            for qi in 0..pc.getParameterCount() {
                let Some(q) = ComRef::from_raw(pc.getParameterData(qi)) else {
                    continue;
                };
                let count = q.getPointCount();
                if count <= 0 {
                    continue;
                }
                let mut offset = 0;
                let mut v = 0.0;
                if q.getPoint(count - 1, &mut offset, &mut v) != kResultOk {
                    continue;
                }
                let id = q.getParameterId();
                if id == BYPASS_ID {
                    self.shared.set_bypass(v);
                } else if let Some(i) = index_of_id(id) {
                    self.shared.set_norm(i, v);
                }
            }
        }
        let n = d.numSamples.max(0) as usize;
        if n == 0 {
            return kResultOk;
        }
        if d.symbolicSampleSize as SymbolicSampleSizes != SymbolicSampleSizes_::kSample32 {
            return kResultFalse;
        }
        let a = &mut *self.audio.get();
        let mut ins = [ptr::null::<f32>(); 2];
        let mut inp = 0;
        if self.input_active.load(Ordering::Relaxed) && d.numInputs > 0 && !d.inputs.is_null() {
            let bus = &*d.inputs;
            let ch = bus.__field0.channelBuffers32;
            if !ch.is_null() {
                inp = bus.numChannels.clamp(0, 2) as usize;
                for (j, slot) in ins.iter_mut().enumerate().take(inp) {
                    if bus.silenceFlags & (1 << j) == 0 {
                        *slot = *ch.add(j);
                    }
                }
            }
        }
        let mut outs = [ptr::null_mut::<f32>(); 2];
        if self.output_active.load(Ordering::Relaxed) && d.numOutputs > 0 && !d.outputs.is_null() {
            let bus = &mut *d.outputs;
            let ch = bus.__field0.channelBuffers32;
            bus.silenceFlags = 0;
            if !ch.is_null() {
                for (j, slot) in outs
                    .iter_mut()
                    .enumerate()
                    .take(bus.numChannels.clamp(0, 2) as usize)
                {
                    *slot = *ch.add(j);
                }
            }
        }
        if !a.prepared {
            for p in outs {
                if !p.is_null() {
                    ptr::write_bytes(p, 0, n);
                }
            }
            return kResultOk;
        }
        let s = &self.shared;
        let v = s.values();
        let bypass = s.bypassed();
        let playing = !d.processContext.is_null()
            && (*d.processContext).state & ProcessContext_::StatesAndFlags_::kPlaying as u32 != 0;
        let reset = s.reset.swap(false, Ordering::AcqRel)
            || a.was_bypassed != bypass
            || (a.playing && !playing);
        a.was_bypassed = bypass;
        a.playing = playing;
        let list = if self.events_active.load(Ordering::Acquire) {
            ComRef::from_raw(d.outputEvents)
        } else {
            None
        };
        let Audio {
            engine,
            preview,
            port,
            ..
        } = a;
        port.begin(&list, reset);
        let mode = v[MODE] as usize;
        if reset {
            engine.reset(&mut |m| preview.event(m, mode));
        }
        match s.command.swap(0, Ordering::AcqRel) {
            1 => {
                engine.learn = Some(learn::Learner::default());
                s.learn_progress.store(1, Ordering::Release);
            }
            2 => {
                engine.learn = None;
                s.learn_progress.store(0, Ordering::Release);
            }
            _ => {}
        }
        engine.configure(&v, s.profile.load(Ordering::Acquire), &mut |m| {
            preview.event(m, mode);
            port.send(&list, 0, m);
        });
        let dry = f32::from(bypass || v[OUTPUT] == 2.);
        let wet = f32::from(!bypass && v[OUTPUT] == 0.);
        if a.cold {
            a.dry = dry;
            a.wet = wet;
            a.cold = false;
        }
        let step = 1. / (0.004 * a.sample_rate as f32);
        for i in 0..n {
            let sample = |ch: usize| {
                if ins[ch].is_null() {
                    return 0.;
                }
                let x = *ins[ch].add(i);
                if x.is_finite() {
                    x
                } else {
                    0.
                }
            };
            let l = sample(0);
            let r = if inp == 1 { l } else { sample(1) };
            if !bypass {
                engine.push((l + r) * 0.5, &mut |m| {
                    preview.event(m, mode);
                    port.send(&list, i as i32, m);
                });
            }
            a.dry += (dry - a.dry).clamp(-step, step);
            a.wet += (wet - a.wet).clamp(-step, step);
            let sound = preview.next_sample() * a.wet;
            for (ch, p) in outs.iter().enumerate() {
                if !p.is_null() {
                    *p.add(i) = sound + a.dry * if ch == 0 { l } else { r };
                }
            }
        }
        if let Some(word) = engine.learned.take() {
            if word != 0 && s.command.load(Ordering::Acquire) == 0 {
                s.profile.store(word, Ordering::Release);
                s.notify_profile.store(true, Ordering::Release);
            }
            s.learn_progress
                .store(if word == 0 { u32::MAX } else { 0 }, Ordering::Release);
        } else if let Some(learner) = &engine.learn {
            s.learn_progress
                .store(learner.count as u32 + 1, Ordering::Relaxed);
        }
        s.meter.store(engine.level.to_bits(), Ordering::Relaxed);
        s.notes.store(engine.notes, Ordering::Relaxed);
        kResultOk
    }
    unsafe fn getTailSamples(&self) -> u32 {
        (self.shared.sample_rate() * 1.55) as u32
    }
}

impl IProcessContextRequirementsTrait for Plugin {
    unsafe fn getProcessContextRequirements(&self) -> u32 {
        IProcessContextRequirements_::Flags_::kNeedTransportState as u32
    }
}

impl IEditControllerTrait for Plugin {
    // The component and the controller are one object, so "setState" on the component has
    // already applied this state.
    unsafe fn setComponentState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }
    // the controller keeps no state of its own
    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }
    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kNotImplemented
    }
    unsafe fn getParameterCount(&self) -> i32 {
        NUM_HOST_PARAMS as i32
    }
    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        if index < 0 || index as usize >= NUM_HOST_PARAMS || info.is_null() {
            return kInvalidArgument;
        }
        let i = &mut *info;
        i.unitId = 0;
        i.flags = ParameterInfo_::ParameterFlags_::kCanAutomate;
        match PARAMS.get(index as usize) {
            Some(p) => {
                i.id = p.id;
                copy_wstring(p.name, &mut i.title);
                copy_wstring(p.name, &mut i.shortTitle);
                copy_wstring(p.unit, &mut i.units);
                if p.step_count() > 0 {
                    i.flags |= ParameterInfo_::ParameterFlags_::kIsList;
                }
                i.stepCount = p.step_count();
                i.defaultNormalizedValue = p.default_norm();
            }
            None => {
                i.id = BYPASS_ID;
                copy_wstring("Bypass", &mut i.title);
                copy_wstring("Bypass", &mut i.shortTitle);
                copy_wstring("", &mut i.units);
                i.stepCount = 1;
                i.defaultNormalizedValue = 0.0;
                i.flags |= ParameterInfo_::ParameterFlags_::kIsBypass;
            }
        }
        kResultOk
    }
    unsafe fn getParamStringByValue(&self, id: u32, v: f64, s: *mut String128) -> tresult {
        if s.is_null() || !v.is_finite() {
            return kInvalidArgument;
        }
        let text = if id == BYPASS_ID {
            (if v >= 0.5 { "On" } else { "Off" }).to_string()
        } else {
            match index_of_id(id) {
                Some(i) => PARAMS[i].display(v),
                None => return kInvalidArgument,
            }
        };
        copy_wstring(&text, &mut *s);
        kResultOk
    }
    unsafe fn getParamValueByString(&self, id: u32, s: *mut TChar, v: *mut f64) -> tresult {
        if s.is_null() || v.is_null() {
            return kInvalidArgument;
        }
        let text = read_wstring(s);
        let parsed = if id == BYPASS_ID {
            parse_switch(&text)
        } else {
            let Some(i) = index_of_id(id) else {
                return kInvalidArgument;
            };
            PARAMS[i].try_parse(&text)
        };
        let Some(value) = parsed else {
            return kResultFalse;
        };
        *v = value;
        kResultOk
    }
    unsafe fn normalizedParamToPlain(&self, id: u32, v: f64) -> f64 {
        match index_of_id(id) {
            Some(i) => PARAMS[i].from_norm(v) as f64,
            None => v,
        }
    }
    unsafe fn plainParamToNormalized(&self, id: u32, p: f64) -> f64 {
        match index_of_id(id) {
            Some(i) => PARAMS[i].to_norm(p as f32),
            None => p,
        }
    }
    unsafe fn getParamNormalized(&self, id: u32) -> f64 {
        self.shared.param_norm_by_id(id).unwrap_or(0.0)
    }
    unsafe fn setParamNormalized(&self, id: u32, v: f64) -> tresult {
        let ok = if id == BYPASS_ID {
            self.shared.set_bypass(v)
        } else {
            match index_of_id(id) {
                Some(i) => self.shared.set_norm(i, v),
                None => false,
            }
        };
        if ok {
            kResultOk
        } else {
            kInvalidArgument
        }
    }
    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let new = ComRef::from_raw(handler).map(|r| r.to_com_ptr());
        if let Ok(mut h) = self.shared.handler.lock() {
            *h = new;
        }
        kResultOk
    }
    unsafe fn createView(&self, name: *const c_char) -> *mut IPlugView {
        if name.is_null() || std::ffi::CStr::from_ptr(name).to_bytes() != b"editor" {
            return ptr::null_mut();
        }
        editor::EditorView::create(self.shared.clone())
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        let i = &mut *info;
        copy_cstring(VENDOR, &mut i.vendor);
        copy_cstring("", &mut i.url);
        copy_cstring("", &mut i.email);
        i.flags = PFactoryInfo_::FactoryFlags_::kUnicode as int32;
        kResultOk
    }
    unsafe fn countClasses(&self) -> i32 {
        1
    }
    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        let i = &mut *info;
        i.cid = class_id();
        i.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring("Audio Module Class", &mut i.category);
        copy_cstring(NAME, &mut i.name);
        kResultOk
    }
    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        *obj = ptr::null_mut();
        if *(cid as *const TUID) != class_id() {
            return kInvalidArgument;
        }
        let Some(inst) = ComWrapper::new(Plugin::new()).to_com_ptr::<FUnknown>() else {
            return kNoInterface;
        };
        let p = inst.as_ptr();
        ((*(*p).vtbl).queryInterface)(p, iid as *mut TUID, obj)
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        let i = &mut *info;
        i.cid = class_id();
        i.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring("Audio Module Class", &mut i.category);
        copy_cstring(NAME, &mut i.name);
        i.classFlags = 0;
        copy_cstring(
            if SIDECHAIN {
                "Instrument|Synth"
            } else {
                "Fx|Tools"
            },
            &mut i.subCategories,
        );
        copy_cstring(VENDOR, &mut i.vendor);
        copy_cstring(VERSION, &mut i.version);
        copy_cstring("VST 3.8.0", &mut i.sdkVersion);
        kResultOk
    }
}

#[no_mangle]
extern "system" fn InitDll() -> bool {
    true
}

#[no_mangle]
extern "system" fn ExitDll() -> bool {
    #[cfg(windows)]
    editor::unregister_window_class();
    true
}

#[no_mangle]
extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory)
        .to_com_ptr::<IPluginFactory>()
        .map(|p| p.into_raw())
        .unwrap_or(ptr::null_mut())
}
