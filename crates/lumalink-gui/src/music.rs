// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! A music track played from the explorer, one at a time: on Windows by the system's own PlaySound, from a WAV held in
//! memory. Elsewhere there is no player, and the explorer shows no Play button.

/// Whether this system has the player.
pub const CAN_PLAY: bool = cfg!(windows);

#[cfg(windows)]
mod player {
    use std::ffi::c_void;
    use std::sync::Mutex;

    /// The WAV playing now. PlaySound reads it while it plays, so it is kept until the next starts or it is stopped.
    static PLAYING: Mutex<Option<Vec<u8>>> = Mutex::new(None);

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut c_void, flags: u32) -> i32;
    }

    fn silence() {
        // SAFETY: a null sound stops whatever this process plays, and returns once it has stopped.
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
    }

    /// Plays `wav`; `wait`: to its end before it returns, which is when the system says whether it read as a sound
    /// (a sound played without waiting is said to play before it is read).
    pub fn play(wav: Vec<u8>, wait: bool) -> bool {
        let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        silence();
        let wav = playing.insert(wav);
        let flags = SND_MEMORY | SND_NODEFAULT | if wait { 0 } else { SND_ASYNC };
        // SAFETY: with SND_MEMORY the sound is the WAV's bytes; they stay in PLAYING, unmoved, until the next play or a
        // stop, each of which silences it first.
        unsafe { PlaySoundW(wav.as_ptr().cast(), std::ptr::null_mut(), flags) != 0 }
    }

    pub fn stop() {
        let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        silence();
        *playing = None;
    }
}

#[cfg(not(windows))]
mod player {
    pub fn play(_wav: Vec<u8>, _wait: bool) -> bool {
        false
    }

    pub fn stop() {}
}

/// Plays the WAV `wav` in place of what plays now; false when the system would not play it.
pub fn play(wav: Vec<u8>) -> bool {
    player::play(wav, false)
}

/// Stops what plays.
pub fn stop() {
    player::stop()
}

#[cfg(all(test, windows))]
mod tests {
    /// A WAV of `frames` of silence: 16-bit stereo at 32000 a second, as the explorer makes of a track.
    fn silence(frames: u32) -> Vec<u8> {
        let size = frames * 4;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + size).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for (value, bytes) in [(16u32, 4), (1, 2), (2, 2), (32000, 4), (128_000, 4), (4, 2), (16, 2)] {
            wav.extend_from_slice(&value.to_le_bytes()[..bytes]);
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&size.to_le_bytes());
        wav.resize(wav.len() + size as usize, 0);
        wav
    }

    #[test]
    #[ignore = "needs a sound device (it plays silence)"]
    fn a_wav_in_memory_plays_and_stops_and_what_is_not_one_does_not() {
        // Played to its end, the system says it read the WAV as a sound.
        assert!(super::player::play(silence(3200), true), "the system's player refused a WAV");
        // Bytes that are no WAV are refused, not played as the system's default sound.
        assert!(!super::player::play(b"RIFF....WAVEnot a sound".to_vec(), true));
        // As the explorer plays a track: a second replaces the first while it plays, and a stop ends it.
        assert!(super::play(silence(64_000)));
        assert!(super::play(silence(32_000)));
        super::stop();
        super::stop();
    }
}
