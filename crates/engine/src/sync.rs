//! Keeps sound and picture together: the sound runs only while the picture of
//! that moment is up. Otherwise both wait, and go on together.
use crate::player::Player;
use crate::preview::Shown;
use std::time::{Duration, Instant};

/// How far the picture may lag before everything waits. A hiccup shorter than
/// this cannot be noticed; stopping for it could.
pub const SLACK: f64 = 0.04;
/// Pictures lying ready before playing begins, in seconds: at first, and at most.
const LEAST: f64 = 0.1;
const MOST: f64 = 0.8;
/// How long sound may run between two looks at the picture.
pub const LEASH: f64 = 0.25;

#[derive(Debug, PartialEq)] pub enum Did { Nothing, /** playing goes on, after waiting this long */ Began(Duration), /** the picture fell behind: waiting for it */ Stopped }
pub struct Sync { since: Option<Instant>, /** grows each time playing has to stop, so that it does not have to again */ pub cushion: f64, began: Instant }
impl Default for Sync { fn default() -> Self { Sync { since: None, cushion: LEAST, began: Instant::now() } } }
impl Sync {
    /// Play was pressed or the playhead was put elsewhere (the player is cued).
    pub fn cue(&mut self) { self.since = Some(Instant::now()); }
    pub fn reset(&mut self) { self.since = None; }
    /// How long everything has been waiting.
    pub fn waiting(&self) -> Option<Duration> { self.since.map(|s| s.elapsed()) }
    /// After each look at the picture while playing.
    pub fn step(&mut self, s: &Shown, pl: &Player) -> Did {
        if pl.held() {
            let since = *self.since.get_or_insert_with(Instant::now);
            if !s.ready { return Did::Nothing; }
            self.since = None; self.began = Instant::now(); pl.allow(LEASH); pl.hold(false);
            return Did::Began(since.elapsed());
        }
        if s.lag <= SLACK {
            pl.allow(LEASH);
            // A good while without trouble: whatever was in the way is over.
            if self.cushion > LEAST && self.began.elapsed().as_secs() >= 20 { self.cushion = LEAST; }
            return Did::Nothing;
        }
        pl.hold(true); self.since = Some(Instant::now());
        self.cushion = (self.cushion * 2.0).clamp(0.25, MOST);
        Did::Stopped
    }
}
