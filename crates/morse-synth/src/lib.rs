//! Synthetic Morse audio and video with exact ground truth.

mod audio;
mod channel;
mod error;

pub use audio::{effective_rise, render_audio, write_wav, ToneParams};
pub use channel::{Agc, ChannelParams, FlatFading, QrmTone, SNR_REF_BW_HZ};

mod fist;
pub use error::SynthError;
pub use fist::{apply_fist, Fist};

mod video;
pub use video::{frames_per_dit, render_frames, write_y4m, VideoParams};

mod dataset;
pub use dataset::{case_spans, expand_matrix, generate, CaseSpec, Condition, Matrix, Truth, VideoCondition};

mod taps;
pub use taps::{render_taps, tap_events, taps_snr_ref_db, TapParams};
