//! The one sound: a drop that falls into still water.
//!
//! It is worked out here rather than recorded. A drop sounds because the bubble it leaves rings
//! like a bell, higher and higher while it rises, and is gone in a tenth of a second.

const RATE: u32 = 44_100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
    /// Somebody asks: one light drop.
    Asks,
    /// Something has landed: a fuller one, and a small one after it.
    Lands,
}

/// One bubble that starts to ring at `start` seconds, with this pitch, length and loudness.
struct Bubble {
    start: f32,
    pitch: f32,
    dies: f32,
    loud: f32,
}

fn bubbles(drop: Drop) -> Vec<Bubble> {
    let bubble = |start, pitch, dies, loud| Bubble {
        start,
        pitch,
        dies,
        loud,
    };
    match drop {
        Drop::Asks => vec![
            bubble(0., 760., 0.050, 0.62),
            bubble(0.016, 1530., 0.022, 0.16),
        ],
        Drop::Lands => vec![
            bubble(0., 470., 0.075, 0.80),
            bubble(0.012, 960., 0.034, 0.22),
            bubble(0.128, 880., 0.042, 0.34),
        ],
    }
}

/// The sound as numbers from -1 to 1.
fn samples(drop: Drop) -> Vec<f32> {
    let bubbles = bubbles(drop);
    let seconds = 0.52;
    let mut out = vec![0f32; (seconds * RATE as f32) as usize];
    for bubble in &bubbles {
        let mut turn = 0f32;
        for (at, sample) in out.iter_mut().enumerate() {
            let t = at as f32 / RATE as f32 - bubble.start;
            if t < 0. {
                continue;
            }
            // It rises by a good fifth while it dies away, and starts without a click.
            let pitch = bubble.pitch * (1. + 0.62 * (1. - (-t / 0.045).exp()));
            turn += pitch / RATE as f32;
            let swell = 1. - (-t / 0.0022).exp();
            let rings = (turn * std::f32::consts::TAU).sin();
            *sample += rings * swell * (-t / bubble.dies).exp() * bubble.loud;
        }
    }
    // A little of the room: two soft echoes, so that it isn't bare.
    for (delay, part) in [(0.031, 0.16), (0.067, 0.09)] {
        let delay = (delay * RATE as f32) as usize;
        for at in (delay..out.len()).rev() {
            out[at] += out[at - delay] * part;
        }
    }
    let end = out.len() as f32;
    for (at, sample) in out.iter_mut().enumerate() {
        let rest = 1. - at as f32 / end;
        *sample = (*sample * (rest * 8.).min(1.) * 0.55).clamp(-1., 1.);
    }
    out
}

/// The sound as a WAV file: one channel, 16 bits.
fn wav(drop: Drop) -> Vec<u8> {
    let samples = samples(drop);
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].map(u16::to_le_bytes).concat());
    out.extend([RATE, RATE * 2].map(u32::to_le_bytes).concat());
    out.extend([2u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for sample in samples {
        out.extend(((sample * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

/// Plays the sounds. Each is made once, when it is first heard.
#[derive(Default)]
pub struct Sounds {
    #[cfg(target_os = "macos")]
    ready: Vec<(Drop, objc2::rc::Retained<objc2::runtime::AnyObject>)>,
    /// They are never freed, because the system still reads one while it plays.
    #[cfg(windows)]
    ready: Vec<(Drop, &'static [u8])>,
}

impl Sounds {
    /// Starts the sound and doesn't wait for it. A sound that can't be played is no reason to say so.
    #[cfg(target_os = "macos")]
    pub fn play(&mut self, drop: Drop) {
        use objc2::msg_send;
        use objc2::rc::{Allocated, Retained};
        use objc2::runtime::{AnyClass, AnyObject, Bool};

        if !self.ready.iter().any(|(ready, _)| *ready == drop) {
            let (Some(data), Some(sound)) = (AnyClass::get(c"NSData"), AnyClass::get(c"NSSound"))
            else {
                return;
            };
            let bytes = wav(drop);
            // SAFETY: documented Foundation and AppKit calls with the types they declare, on the
            // main thread. `dataWithBytes:length:` copies the bytes, and `initWithData:` may fail,
            // which the `Option` holds.
            let made: Option<Retained<AnyObject>> = unsafe {
                let data: Retained<AnyObject> = msg_send![data, dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                let blank: Allocated<AnyObject> = msg_send![sound, alloc];
                msg_send![blank, initWithData: &*data]
            };
            let Some(made) = made else { return };
            self.ready.push((drop, made));
        }
        let Some((_, sound)) = self.ready.iter().find(|(ready, _)| *ready == drop) else {
            return;
        };
        // SAFETY: as above. A sound that still plays is stopped first, because `play` refuses then.
        unsafe {
            let _: Bool = msg_send![&**sound, stop];
            let _: Bool = msg_send![&**sound, play];
        }
    }

    #[cfg(windows)]
    pub fn play(&mut self, drop: Drop) {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

        let ready = self.ready.iter().find(|(ready, _)| *ready == drop);
        let sound = ready.map(|(_, sound)| *sound).unwrap_or_else(|| {
            let sound: &'static [u8] = Vec::leak(wav(drop));
            self.ready.push((drop, sound));
            sound
        });
        // SAFETY: with `SND_MEMORY` the name is a WAV file in memory, and this one stays for ever.
        unsafe {
            PlaySoundW(
                sound.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    pub fn play(&mut self, _: Drop) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_is_short_quiet_and_without_a_click() {
        for drop in [Drop::Asks, Drop::Lands] {
            let samples = samples(drop);
            let peak = samples.iter().fold(0f32, |most, s| most.max(s.abs()));
            assert!(peak > 0.15 && peak < 0.6, "{drop:?} peaks at {peak}");
            assert_eq!(samples[0], 0.);
            assert!(samples.last().unwrap().abs() < 0.001);
            let half = samples.len() / 2;
            let power = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>();
            assert!(power(&samples[half..]) < power(&samples[..half]) * 0.01);
        }
    }

    #[test]
    fn the_wav_says_how_long_it_is() {
        let wav = wav(Drop::Asks);
        let said = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(said, wav.len() - 44);
        assert_eq!(&wav[..4], b"RIFF");
    }
}
