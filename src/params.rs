//! Stable VST ids; indices are only for the internal parameter array.
pub const MODE: usize = 0;
pub const GUARD: usize = 1;
pub const GATE: usize = 2;
pub const HOLD: usize = 3;
pub const TOUCH: usize = 4;
pub const OUTPUT: usize = 5;
pub const BEND: usize = 6;
pub const BREATH: usize = 7;
pub const BYPASS_ID: u32 = 1000;
pub const NUM_PARAMS: usize = 8;
pub type Values = [f32; NUM_PARAMS];

pub struct Param {
    pub id: u32,
    pub name: &'static str,
    pub unit: &'static str,
    min: f32,
    max: f32,
    pub default: f32,
    pub options: &'static [&'static str],
}
const fn slider(
    id: u32,
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> Param {
    Param {
        id,
        name,
        unit,
        min,
        max,
        default,
        options: &[],
    }
}
const fn menu(
    id: u32,
    name: &'static str,
    options: &'static [&'static str],
    default: f32,
) -> Param {
    Param {
        id,
        name,
        options,
        default,
        min: 0.,
        max: (options.len() - 1) as f32,
        unit: "",
    }
}
pub const PARAMS: [Param; NUM_PARAMS] = [
    menu(0, "Instrument", &["Piano", "Sax", "Strings"], 0.),
    slider(1, "Guard", "%", 0., 100., 62.),
    slider(2, "Gate", "dB", -78., -18., -54.),
    slider(3, "Release", "ms", 20., 280., 65.),
    slider(4, "Touch", "%", 0., 100., 55.),
    menu(5, "Monitor", &["Preview", "MIDI only", "Dry"], 0.),
    menu(6, "Sax bend", &["Off", "On"], 1.),
    menu(7, "Sax breath CC2", &["Off", "On"], 1.),
];
pub fn defaults() -> Values {
    PARAMS.each_ref().map(|p| p.default)
}
pub fn index_of_id(id: u32) -> Option<usize> {
    PARAMS.iter().position(|p| p.id == id)
}
pub fn parse_switch(s: &str) -> Option<f64> {
    PARAMS[BEND].try_parse(s)
}
impl Param {
    pub fn step_count(&self) -> i32 {
        self.options.len().saturating_sub(1) as i32
    }
    pub fn clamp(&self, v: f32) -> f32 {
        if !v.is_finite() {
            return self.default;
        }
        let v = v.clamp(self.min, self.max);
        if self.options.is_empty() {
            v
        } else {
            v.round()
        }
    }
    pub fn from_norm(&self, n: f64) -> f32 {
        self.clamp(self.min + (self.max - self.min) * n as f32)
    }
    pub fn to_norm(&self, v: f32) -> f64 {
        ((self.clamp(v) - self.min) / (self.max - self.min)) as f64
    }
    pub fn default_norm(&self) -> f64 {
        self.to_norm(self.default)
    }
    pub fn display(&self, n: f64) -> String {
        let v = self.from_norm(n);
        if let Some(s) = self.options.get(v as usize) {
            return s.to_string();
        }
        format!("{v:.1}")
    }
    pub fn try_parse(&self, s: &str) -> Option<f64> {
        let s = s.trim();
        if let Some(i) = self.options.iter().position(|v| v.eq_ignore_ascii_case(s)) {
            return Some(self.to_norm(i as f32));
        }
        let v: f32 = s.trim_end_matches(self.unit).trim().parse().ok()?;
        v.is_finite().then(|| self.to_norm(v))
    }
}
