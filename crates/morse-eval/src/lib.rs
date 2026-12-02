//! Evaluation harness: run any decoder over a synthetic dataset and report
//! CER/WER and speed per condition.

mod codetext;
mod hamtext;
mod harness;
mod heldout;
mod langs;
mod metrics;
mod rbn;

pub use codetext::{call_accuracy, calls_in, code_cases, contest_snippet, table_call, CODES_JITTERS, CODES_KINDS, CODES_SEED, CODES_SNRS, CODES_WPMS};
pub use hamtext::{call, ham_corpus};
pub use harness::{report, run, run_filtered, CaseResult, Decoder, GroupRow, M2Decoder, MediumDecoder, OracleDecoder, Report, Stats, StreamingDecoder};
pub use heldout::{
    chars_per_min, heldout_cases, heldout_cases_seeded, heldout_cases_with, noise_pcm, realistic_cases, HeldoutCase, TextSet, FRESH_EN, FRESH_HAM, HELDOUT_EN, HELDOUT_HAM,
    HELDOUT_SEED, NOISE_KINDS, REALISTIC_CONDS, REALISTIC_WPMS, REPORT_SEEDS, TUNING_SEEDS,
};
pub use langs::{
    lang_cases, load_packs, pack_spec, pick_words, reference, spec_table, split_corpus, usable_words, LangCase, PackSpec, HELDOUT_SHARE, LANG_SEED, LANG_SNRS, LANG_WPMS,
    PACK_SPECS,
};
pub use metrics::{cer, normalize, wer};
pub use rbn::{call_tokens, chance_match_rate, load_rbn, rbn_file_in, rbn_url, sideband, spots_in, unreadable_call_tokens, ClipWindow, Spot};
