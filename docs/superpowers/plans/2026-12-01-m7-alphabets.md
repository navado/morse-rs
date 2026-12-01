# M7 — Alphabets and language packs (results)

Phase 4 of `2026-12-01-roadmap-to-release.md`, done on `main`.

## What was built

- **Tables** (`morse-core`: `alphabet.rs`, `tables.rs`, `hangul.rs`, `american.rs`). `CodeTable` maps codes to text and back. It enforces unique codes and normalises and composes text per table. Also `encode_with` and `TABLES`. The tables:
  - **ITU Latin** (`itu`).
  - **Latin extensions**:
    - `latin-de`: Ä Ö Ü ß CH
    - `latin-pl`
    - `latin-es`: Ñ CH
    - `latin-sv`: Å Ä Ö
    - `latin-no`: Æ Ø Å
  - **Cyrillic**:
    - `cyrillic-ru`
    - `cyrillic-uk`: Regulation variant, with Ї `.---.` as en.wikipedia gives it
    - `cyrillic-bg`
  - **Greek, Hebrew, Arabic, Persian**:
    - `greek`: the obsolete diphthongs decode only
    - `hebrew`: final forms map to the base letter
    - `arabic`
    - `persian`: ق is `...---`
  - **Wabun**:
    - The full kana table, plus ゛ ゜ ー 、 」 （ ） and digits.
    - `DO` (`-..---`) enters Wabun and `SN` (`...-.`) leaves it.
    - Voiced kana are sent as kana + dakuten and joined again on output.
  - **SKATS**:
    - 26 jamo, each on its Latin letter.
    - Double consonants and compound vowels are sent as two jamo.
    - Composition back into syllables is a DP over readings that picks the most frequent syllables (syllable list in the `ko` pack). This settles cases like 아까 vs 악가.
  - **American Morse**:
    - Codes with internal spaces and long dashes.
    - Timing after Pope (1881): dot 1, dash 3, L 6, gaps 1 / 2 (inside spaced letters) / 3 / 6.
    - The zero's dash is 9 units. Pope draws it as long as L; Wikipedia calls it longer. It is set longer so the two codes stay apart.
    - `american_timeline` lives in core. `decode_american` in the decoder uses its own log-normal duration classes (spread 0.15) and a beam search over the American table, scored by the English prior.
  - **Chinese telegraph code** (`ctc`):
    - ITU digits, plus a `Codebook` of 7 079 `kMainlandTelegraph` entries from Unihan (Unicode License v3).
    - The codebook travels in the `zh` pack.
  - **Sources**: Wikipedia tables in en, ru, uk, bg, el, he, ar, fa, de, es, ja and ko; ITU-R M.1677-1; Pope 1881. They are cited in code comments. Recorded disagreements:
    - Wabun `.-.-..`: 」 or 。
    - the two Ukrainian variants
    - Russian Ъ
    - Korean ㅐ / ㅔ
    - American 0
- **Packs** (`morse-decoder/src/pack.rs`). `MPK1` is a versioned binary format; packs over 300 KB are refused on load. A pack holds:
  - the table;
  - a trigram model over the table's symbols: dense bigram, seen trigrams and back-off weights, Witten-Bell, `-ln p` quantised in 0.06-nat steps;
  - an optional syllable list;
  - an optional codebook.

  API: `Pack::from_bytes` / `to_bytes`, `register_pack`, and `ActivePacks` in `DecoderConfig::packs`. `ActivePacks` is `Copy` and serialises as a list of ids, at most 16. `en` (ITU plus the existing prior) is built in. An empty `packs` decodes exactly as before.
- **Decoding**:
  - Every lattice state carries an alphabet.
  - At a word gap, a state may switch alphabet for `switch_penalty` (default 3 nats).
  - `DO` forces Wabun and `SN` returns to the home alphabet. Wabun is entered and left only this way.
  - The beam is kept per alphabet.
  - `DecodeResult::segments` gives, per segment: alphabet, table, composed text and start/end times. It is filled only when packs are set, so the default JSON is unchanged.
  - Streaming reads with the packs, but its tokens are not composed (kana + ゛, jamo, digit groups).
- **Build**:
  - `scripts/fetch-corpora.sh` (with `clean-corpus.py`) downloads public-domain Gutenberg and Aozora texts, CC BY-SA Wikipedia articles, and Unihan into `data/lm/` (git-ignored).
  - Japanese is converted to katakana with pykakasi (GPL-3.0), used only as a build tool.
  - `build-pack` trains each model on the first 90 % of its corpus (`split_corpus`).
  - `packs/SOURCES.md` lists every source and licence.
- **CLI**:
  - `morse decode --packs ru,el` adds the built-in `en`. Options: `--no-latin`, `--pack-file`, `--switch-penalty`.
  - `morse decode --american`
  - `morse stream --packs`
  - `morse packs list`
  - `build.rs` bundles `packs/` into the CLI binary only.
- **WASM**:
  - New exports: `md_alloc_u8`, `md_free_u8`, `md_pack_load`, `md_set_packs`.
  - The existing exports are unchanged. Checked in Node: load `ru.mpk`, then set `en,ru`.
  - Size: 592 KB → 1.02 MB (limit 2 MB). Packs load separately.
- **Synth**: `Matrix::table` / `CaseSpec::table`, and `morse-synth --text … --table … --wav …`, work for any table, American timing included.
- **Eval**:
  - `morse-langs` computes held-out CER per language and alphabet ID, and runs the mixed-traffic and American cases.
  - `datasets/m7-heldout.json` holds 12 held-out texts per language for `tests/acceptance_m7.rs`.

## Packs (all ≤ 300 KB)

| pack | table | KB | pack | table | KB |
|---|---|---|---|---|---|
| ru | cyrillic-ru | 66.9 | ja | wabun | 233.3 |
| uk | cyrillic-uk | 71.6 | ko | skats | 70.4 |
| bg | cyrillic-bg | 63.0 | de | latin-de | 53.9 |
| el | greek | 49.4 | es | latin-es | 37.0 |
| he | hebrew | 57.8 | pl | latin-pl | 73.8 |
| ar | arabic | 72.6 | sv | latin-sv | 54.3 |
| fa | persian | 66.4 | zh | ctc | 47.6 |

Corpora: 1.6–4.1 M training characters per language (zh: 1.1 M digits). Public domain: de, es, sv, and part of bg, pl and ja. All the rest is Wikipedia under CC BY-SA 4.0.

## Results

`morse-langs --packs packs --out out/m7-langs.md --repeats 2`. Each language has 36 cases per mode: 3 SNRs × jitter 0 / 0.1 × 15 / 20 / 30 WPM × 2. Texts are 8–12 words from the held-out 10 %.

Modes:
- `locked`: the language's pack alone.
- `auto`: built-in `en` plus the pack.
- `all`: all 15 packs.

Each cell is CER %. In brackets: alphabet-ID accuracy, the share of cases where the alphabet holding most characters is the right one.

| lang | locked clean / 12 / 6 dB | auto clean / 12 / 6 dB | all clean / 12 / 6 dB |
|---|---|---|---|
| ru | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.43 / 0.69 / 1.33 (97) |
| uk | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.76 / 0.00 / 0.00 (100) |
| bg | 0.00 / 0.00 / 0.00 | 0.67 / 0.78 / 0.00 (100) | 0.67 / 1.24 / 0.00 (100) |
| el | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.00 / 0.00 / 0.00 (100) |
| he | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 2.34 / 0.99 / 0.00 (100) |
| ar | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 2.38 / 0.54 / 0.26 (100) |
| fa | 0.14 / 0.00 / 0.00 | 0.14 / 0.00 / 0.00 (100) | 0.14 / 0.83 / 0.00 (100) |
| ja | 0.15 / 0.00 / 0.00 | 0.15 / 0.00 / 0.00 (100) | 0.15 / 0.00 / 0.00 (100) |
| ko | 0.00 / 0.00 / 0.00 | 0.00 / 0.64 / 0.00 (100) | 0.00 / 1.68 / 0.00 (100) |
| de | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.00 / 0.00 / 0.00 (100) |
| es | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.00 / 1.77 / 0.00 (100) |
| pl | 0.00 / 0.00 / 0.11 | 0.00 / 0.00 / 0.11 (100) | 0.00 / 3.33 / 3.02 (100) |
| sv | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.00 / 0.80 / 5.88 (100) |
| zh | 0.00 / 0.00 / 0.00 | 0.00 / 0.00 / 0.00 (100) | 0.00 / 0.00 / 0.00 (100) |

Mixed traffic and American Morse (packs `en` + the language; 12 cases per SNR). In brackets: the decoded alphabet sequence equals the sent one, % of cases.

| case | clean | 12 dB | 6 dB |
|---|---|---|---|
| `mix-ru`: Russian text, `DE <Latin call>` inside | 0.81 (100) | 0.00 (100) | 0.46 (100) |
| `mix-ja`: `CQ DE <call>`, `<DO>` kana `<SN>`, `<call> K` | 0.00 (100) | 0.00 (100) | 0.00 (100) |
| `american`: English, jitter 0 / 0.1 | 0.00 | 0.15 | 0.33 |

- **Target < 1 % CER at ≥ 12 dB per language**: met in `locked` and `auto` for all 14 languages. The acceptance test gates both modes at < 1 % on the committed texts (clean and 12 dB); they measured 0.00 % for every language.
- **Mixed traffic**: 12/12 alphabet sequences right in the acceptance test (gate ≥ 90 %), CER 1.06 % (gate < 2 %).
- **Default behaviour unchanged**, identical to before the change:

  | check | before | after |
  |---|---|---|
  | `morse-heldout` ≥ 3 dB, batch | 4.52 % | 4.52 % |
  | `morse-heldout` ≥ 3 dB, stream | 4.55 % | 4.55 % |
  | M1 batch (`kind=audio`) | 28.31 % | 28.31 % |

  Every cell of the held-out reports is identical.

### Tuning (seed 4242, `--seed 4242`, not the report seed)

- **Switch penalty** (mixed-ru segment sequence right):

  | penalty | mixed-ru | other effect |
  |---|---|---|
  | 6 | 53 % | |
  | 4 | 81 % | |
  | 3 | 100 % | |
  | 2 | | Bulgarian, Ukrainian and Hebrew words start to be read as Latin |

  Before Wabun was restricted to its shifts, low penalties also broke Japanese.
- **American duration spread** (CER):

  | spread | CER |
  |---|---|
  | 0.28 | 4.6 % |
  | 0.25 | 3.9 % |
  | 0.2 | 0.70 % |
  | 0.15 | 0.28 % |

## Taps orientation (M5 follow-up)

`decode_taps` now takes the best reading of each orientation from the segmental search (press and release as labelled, and swapped). It decodes both and keeps the one with the higher mean prior log-probability per character (unknown groups cost 6 nats each). The swapped reading must win by 0.3 nats per character. The margin was tuned on a taps matrix with seed 777001:

| margin | 12 dB CER |
|---|---|
| 0 | 15.6 % |
| 0.3 | 15.25 % |

Results at 12 dB:

| set | before | after |
|---|---|---|
| tuning seed (777001) | 19.55 % | 15.25 % |
| `m5-matrix.json`, mean | 12.64 % | 12.64 % |
| `m5-matrix.json`, jitter 0.15 cell | 19.53 % | 19.53 % |
| `m5-matrix.json`, jitter 0 cell | 5.76 % | 5.76 % |

Inverting the old output directly (gaps as marks) did not help, because the search caps marks at 4.5 units, so a wrongly oriented reading has no clean inverse. The remaining m5 errors are missed or extra clicks inside otherwise correct text, not whole-clip inversions.

## Not met / limits

- **All packs active at once.** Alphabet ID by main alphabet is 97–100 %, but single words switch between similar tables: sv ↔ de/no, pl ↔ de, ru ↔ uk/bg. CER reaches 3.3 % at 12 dB (pl) and 5.9 % at 6 dB (sv). With a hint (`en` + one pack) it stays under 1 %.
- **Streaming** does not compose Wabun, SKATS or CTC output and does not report segments. Batch does.
- **American Morse** has its own entry point (`decode_american`, `--american`) and is not auto-detected. Its 0 is assumed longer than L, at 9 units. Only English is scored.
- **Serbian, Macedonian, Turkish, Czech** tables and a **Norwegian/Danish** language model are not built. The `latin-no` table exists.
- **Japanese corpus**: pykakasi readings are sometimes wrong (月が → ガツガ). This affects the language model, not decoding.
- **Russian domestic punctuation** (`......` for the full stop) is not used; Russian keeps the ITU signs.
- **Wabun `.-.-..`** is read as 」 (ja.wikipedia); en.wikipedia gives 。.
- **Taps 12 dB** stays at 12.6 % on m5. The target (< 1 %) is still not met.
