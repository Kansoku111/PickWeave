//! Self contained, versioned little-endian state. Never apply partial input.
use crate::params::*;
pub const MAX_STATE: usize = 4 + NUM_PARAMS * 4 + 4 + 1;
pub struct Loaded {
    pub values: Values,
    pub profile: u32,
    pub bypass: bool,
}
pub fn encode(v: &Values, profile: u32, bypass: bool) -> Vec<u8> {
    let mut bytes = b"PWV1".to_vec();
    for x in v {
        bytes.extend(x.to_le_bytes());
    }
    bytes.extend(profile.to_le_bytes());
    bytes.push(bypass as u8);
    bytes
}
pub fn decode(data: &[u8]) -> Option<Loaded> {
    if data.len() != MAX_STATE || !data.starts_with(b"PWV1") {
        return None;
    }
    let mut v = defaults();
    let mut words = data[4..].as_chunks::<4>().0.iter();
    for (i, s) in v.iter_mut().enumerate() {
        let x = f32::from_le_bytes(*words.next()?);
        if !x.is_finite() {
            return None;
        }
        *s = PARAMS[i].clamp(x);
    }
    let profile = u32::from_le_bytes(*words.next()?);
    if profile != 0
        && (!(26..=72).contains(&(profile & 255))
            || !(2..=66).contains(&((profile >> 8) & 255))
            || profile >> 22 != 0)
    {
        return None;
    }
    let bypass = match data.last()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    Some(Loaded {
        values: v,
        profile,
        bypass,
    })
}
