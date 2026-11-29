//! Evaluation harness: run any decoder over a synthetic dataset and report
//! CER/WER and speed per condition.

mod harness;
mod metrics;

pub use harness::{report, run, CaseResult, Decoder, GroupRow, OracleDecoder, Report, Stats};
pub use metrics::{cer, normalize, wer};
