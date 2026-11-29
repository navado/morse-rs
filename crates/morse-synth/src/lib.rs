//! Synthetic Morse audio and video with exact ground truth.

mod audio;
mod channel;
mod error;

pub use audio::{effective_rise, render_audio, write_wav, ToneParams};
pub use channel::{ChannelParams, QrmTone, SNR_REF_BW_HZ};
pub use error::SynthError;
