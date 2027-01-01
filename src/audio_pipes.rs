//! Which pipes sound because of the keys that are held. Several stops or keys
//! can play the same pipe, for example if a pedal stop borrows from a manual.
//! It still sounds only once.

use std::collections::HashMap;
use std::time::Instant;

/// The voice of a pipe and when it was started.
#[derive(Clone, Copy)]
pub struct PipeStart {
    pub voice_id: u64,
    pub time: Instant,
    /// Engine frame counter, see `ActiveNote::start_frame`.
    pub frame: u64,
}

struct HeldPipe {
    start: PipeStart,
    holders: usize,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PipeKey {
    pub rank_id: String,
    /// Note within the rank
    pub note: u8,
    /// Played as the recorded tremulant of another rank, so without the
    /// calculated one of its own.
    pub is_alt: bool,
}

#[derive(Default)]
pub struct HeldPipes(HashMap<PipeKey, HeldPipe>);

impl HeldPipes {
    /// Adds a holder to a pipe that sounds already, or returns nothing if the
    /// pipe has to be started.
    pub fn join(&mut self, pipe: &PipeKey, is_playing: impl Fn(u64) -> bool) -> Option<PipeStart> {
        let held = self.0.get_mut(pipe);
        // A sample that can't be read any further ends while the key is held
        let held = held.filter(|held| is_playing(held.start.voice_id))?;
        held.holders += 1;
        Some(held.start)
    }

    pub fn start(&mut self, pipe: PipeKey, start: PipeStart) {
        self.0.insert(pipe, HeldPipe { start, holders: 1 });
    }

    /// Returns whether the voice has to end, because nothing else holds it.
    pub fn let_go(&mut self, pipe: &PipeKey, voice_id: u64) -> bool {
        // The pipe may have been started again with another voice
        let held = self.0.get_mut(pipe);
        let Some(held) = held.filter(|held| held.start.voice_id == voice_id) else {
            return true;
        };
        held.holders -= 1;
        let is_last = held.holders == 0;
        if is_last {
            self.0.remove(pipe);
        }
        is_last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(rank_id: &str, note: u8) -> PipeKey {
        PipeKey {
            rank_id: rank_id.to_string(),
            note,
            is_alt: false,
        }
    }

    fn start(voice_id: u64) -> PipeStart {
        PipeStart {
            voice_id,
            time: Instant::now(),
            frame: 0,
        }
    }

    #[test]
    fn a_pipe_ends_with_its_last_holder() {
        let mut pipes = HeldPipes::default();
        let pipe = key("001", 60);
        pipes.start(pipe.clone(), start(1));
        assert!(pipes.join(&pipe, |_| true).is_some_and(|s| s.voice_id == 1));
        assert!(pipes.join(&key("001", 61), |_| true).is_none());
        assert!(pipes.join(&key("002", 60), |_| true).is_none());
        assert!(!pipes.let_go(&pipe, 1));
        assert!(pipes.let_go(&pipe, 1));
        assert!(pipes.join(&pipe, |_| true).is_none());
    }

    #[test]
    fn a_pipe_whose_sample_has_ended_starts_again() {
        let mut pipes = HeldPipes::default();
        let pipe = key("001", 60);
        pipes.start(pipe.clone(), start(1));
        assert!(pipes.join(&pipe, |_| false).is_none());
        pipes.start(pipe.clone(), start(2));
        // The first key must not take the new voice away
        assert!(pipes.let_go(&pipe, 1));
        assert!(pipes.let_go(&pipe, 2));
        assert!(pipes.0.is_empty());
    }
}
