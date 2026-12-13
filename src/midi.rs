//! VST3 event bus writer. Remember only accepted note-ons. Retry rejected
//! note-offs / neutral controller values on the next writable block.
use crate::engine::Midi;
use vst3::{
    ComRef,
    Steinberg::{kResultOk, Vst::*},
};

#[derive(Default)]
pub struct Port {
    active: u128,
    pending: u128,
    bend: bool,
    breath: bool,
    center: bool,
    zero: bool,
}
pub type Events<'a> = Option<ComRef<'a, IEventList>>;
fn put(list: &Events, offset: i32, msg: Midi) -> bool {
    let Some(list) = list else { return false };
    let mut e: Event = unsafe { std::mem::zeroed() };
    e.sampleOffset = offset;
    match msg {
        Midi::On(k, v) => {
            e.r#type = Event_::EventTypes_::kNoteOnEvent as u16;
            e.__field0.noteOn = NoteOnEvent {
                channel: 0,
                pitch: k as i16,
                tuning: 0.,
                velocity: v,
                length: 0,
                noteId: k as i32,
            };
        }
        Midi::Off(k) => {
            e.r#type = Event_::EventTypes_::kNoteOffEvent as u16;
            e.__field0.noteOff = NoteOffEvent {
                channel: 0,
                pitch: k as i16,
                tuning: 0.,
                velocity: 0.,
                noteId: k as i32,
            };
        }
        Midi::Bend(_) | Midi::Breath(_) => {
            e.r#type = Event_::EventTypes_::kLegacyMIDICCOutEvent as u16;
            let (cc, v, v2) = match msg {
                Midi::Bend(b) => (
                    ControllerNumbers_::kPitchBend as u8,
                    (b & 127) as i8,
                    (b >> 7) as i8,
                ),
                Midi::Breath(v) => (2, v as i8, 0),
                _ => return false,
            };
            e.__field0.midiCCOut = LegacyMIDICCOutEvent {
                controlNumber: cc,
                channel: 0,
                value: v,
                value2: v2,
            };
        }
    }
    unsafe { list.addEvent(&mut e) == kResultOk }
}
impl Port {
    pub fn begin(&mut self, list: &Events, flush: bool) {
        if flush {
            self.pending |= self.active;
            self.center |= self.bend;
            self.zero |= self.breath;
        }
        let mut pending = self.pending;
        while pending != 0 {
            let k = pending.trailing_zeros() as u8;
            pending &= pending - 1;
            self.send(list, 0, Midi::Off(k));
        }
        if self.center {
            self.send(list, 0, Midi::Bend(8192));
        }
        if self.zero {
            self.send(list, 0, Midi::Breath(0));
        }
    }
    pub fn send(&mut self, list: &Events, offset: i32, msg: Midi) {
        match msg {
            Midi::On(k, _) => {
                let bit = 1u128 << k;
                if self.active & bit == 0 && put(list, offset, msg) {
                    self.active |= bit;
                }
            }
            Midi::Off(k) => {
                let bit = 1u128 << k;
                if self.active & bit != 0 {
                    if put(list, offset, msg) {
                        self.active &= !bit;
                        self.pending &= !bit;
                    } else {
                        self.pending |= bit;
                    }
                }
            }
            Midi::Bend(v) => {
                if put(list, offset, msg) {
                    self.bend = v != 8192;
                    self.center = false;
                } else if v == 8192 && self.bend {
                    self.center = true;
                }
            }
            Midi::Breath(v) => {
                if put(list, offset, msg) {
                    self.breath = v != 0;
                    self.zero = false;
                } else if v == 0 && self.breath {
                    self.zero = true;
                }
            }
        }
    }
}
