//! Evaluation harness: run any decoder over a synthetic dataset and report
//! CER/WER and speed per condition.

mod hamtext;
mod harness;
mod metrics;
mod rbn;

pub use harness::{report, run, run_filtered, CaseResult, Decoder, GroupRow, M2Decoder, OracleDecoder, Report, Stats, StreamingDecoder};
pub use hamtext::{call, ham_corpus};
pub use metrics::{cer, normalize, wer};
pub use rbn::{call_tokens, load_rbn, spots_in, ClipWindow, Spot};
