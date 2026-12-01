//! Synthetic Morse audio and video with exact ground truth.

mod audio;
mod channel;
mod error;

pub use audio::{effective_rise, render_audio, write_wav, ToneParams};
pub use channel::{ChannelParams, QrmTone, SNR_REF_BW_HZ};
pub use error::SynthError;

mod video;
pub use video::{frames_per_dit, render_frames, write_y4m, VideoParams};

mod dataset;
pub use dataset::{case_spans, expand_matrix, generate, CaseSpec, Condition, Matrix, Truth, VideoCondition};

mod taps;
pub use taps::{render_taps, tap_events, taps_snr_ref_db, TapParams};
