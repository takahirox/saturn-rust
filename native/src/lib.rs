//! The player's core: what the desktop binary (`main.rs`) and the Android
//! library (`android.rs`) share.
#[cfg(target_os = "android")]
mod android;
pub mod audio;
pub mod player;
pub mod scheduling;
pub mod setup;
