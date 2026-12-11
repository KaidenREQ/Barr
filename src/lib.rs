//! Platform-independent core of the Dynamic Island app.
//!
//! Everything here is pure logic so it can be unit-tested without Windows:
//! track selection, time formatting, pet state machine, spring physics,
//! autostart (behind a trait), configuration, timer, battery, reminders,
//! prayer times, timezone, notification queue, sounds and music rhythm.
pub mod autostart;
pub mod battery;
pub mod clock;
pub mod config;
pub mod hijri;
pub mod hotkey;
pub mod lyrics_parse;
pub mod notice;
pub mod pet;
pub mod prayer;
pub mod reminder;
pub mod rhythm;
pub mod select;
pub mod sound;
pub mod store;
pub mod spring;
pub mod timer;
pub mod toastxml;
pub mod track;
pub mod tz;
