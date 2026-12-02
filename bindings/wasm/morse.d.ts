export type Status = "ok" | "no_signal" | "low_confidence";

/** A stretch of the text read with one alphabet (language pack). */
export interface Segment {
  /** Pack id, e.g. "ru" ("en": built-in ITU Latin). */
  alphabet: string;
  /** Code table id, e.g. "cyrillic-ru". */
  table: string;
  text: string;
  start_s: number;
  end_s: number;
}

/** A code token recognised by the active code packs. */
export interface TokenInfo {
  text: string;
  start_s: number;
  end_s: number;
  /** Code pack id, e.g. "ham-q". */
  pack: string;
  kind: string;
  meaning: string;
  /** E.g. the digits of a cut number, or a call sign's country. */
  value?: string;
}

export interface DecodeResult {
  text: string;
  /** Code groups as sent, e.g. [".-", "-...", " "]; " " marks a word break. */
  raw: string[];
  carrier_hz: number | null;
  wpm: number | null;
  snr_db: number | null;
  timing_misfit: number | null;
  status: Status;
  /** Alphabet per segment (present when not empty, e.g. with several packs). */
  segments?: Segment[];
  /** Recognised code tokens (present when not empty, with code packs). */
  tokens?: TokenInfo[];
  /** Conditions the decoder cannot handle, e.g. keying outside 5-60 WPM (present when not empty). */
  warnings?: string[];
}

/** One carrier of `decodeChannels`. */
export interface ChannelDecode {
  /** Rank by strength, 0 = strongest. */
  id: number;
  /** Frequency where the long-term spectrum peaks, Hz. */
  freq_hz: number;
  /** Peak over the spectral floor, dB. */
  snr_db: number;
  /** Lowest and highest frequency of the drift track, Hz. */
  freq_range_hz: [number, number];
  result: DecodeResult;
}

/** A loaded language pack. */
export interface PackInfo {
  id: string;
  name: string;
  /** BCP 47 language tag. */
  lang: string;
  /** Code table id. */
  table: string;
}

/** Supported sample rates, Hz. */
export const MIN_SAMPLE_RATE: number;
export const MAX_SAMPLE_RATE: number;

export type StreamEvent =
  | { kind: "partial"; seg: number; text: string; raw: string; start_s: number; end_s: number }
  | { kind: "revise"; seg: number; text: string; raw: string }
  | { kind: "final"; seg: number; text: string; raw: string }
  | { kind: "meta"; status: Status; carrier_hz: number | null; wpm: number | null; snr_db: number | null }
  | { kind: "code"; token: TokenInfo };

/**
 * Decoder settings. Flat decoder keys (`beam`, `lm_weight`, ...), stream
 * keys (`history_s`, `analysis_hop_s`, ...) or `decoder: {...}`; `pin_hz`
 * pins a stream to one carrier; `channels` applies to `decodeChannels`
 * only (elsewhere a value other than `"all"` throws). Unknown keys throw.
 * See `MorseDecoder.defaultConfig()` for every key.
 */
export type MorseConfig = Record<string, unknown> & { pin_hz?: number; decoder?: Record<string, unknown> };

export type WasmSource = string | URL | ArrayBuffer | ArrayBufferView | Response | WebAssembly.Module;

export class MorseError extends Error {}

/** Manual priors: what the caller already knows about the station. */
export interface MorsePriors {
  wpm?: number;
  carrier_hz?: number;
  /** Pack id, table id or script (e.g. "cyrillic"). */
  alphabet?: string;
  packs?: string[];
  /** Code packs, e.g. ["ham"]. */
  codes?: string[];
  polarity?: "bright" | "dark";
  front_end?: "tone" | "taps" | "video";
  /** 0..1, default 1. */
  weight?: number;
}

/** Versioned session snapshot (see crates/morse-decoder/src/session.rs). */
export type SessionState = { version: number; header: Record<string, unknown>; channels: Record<string, unknown>[]; alphabet: Record<string, unknown>; text_context?: string } & Record<string, unknown>;

export class MorseDecoder {
  /** Load morse.wasm; default: `morse.wasm` next to morse.js. */
  static load(source?: WasmSource): Promise<MorseDecoder>;
  readonly version: string;
  /** Why the instance died (a WebAssembly trap), or null while usable; once set, every call throws. */
  readonly dead: string | null;
  /** Exports wrapped so that a trap marks the instance dead (legacy md_* calls). */
  readonly w: Record<string, unknown> & { memory: WebAssembly.Memory };
  /** Raw exports (no trap handling). */
  readonly raw: WebAssembly.Exports;
  /** Load a language pack (.mpk bytes); name its id in a config's `packs`. */
  loadPack(bytes: ArrayBuffer | ArrayBufferView): PackInfo;
  /** Every loaded language pack, the built-in `en` first. */
  loadedPacks(): PackInfo[];
  defaultConfig(): Record<string, unknown>;
  decodePcm(samples: Float32Array | ArrayLike<number>, sampleRate: number, config?: MorseConfig): DecodeResult;
  /** Multi-channel batch decode: every carrier `config.channels` selects (default "all"), strongest first. */
  decodeChannels(samples: Float32Array | ArrayLike<number>, sampleRate: number, config?: MorseConfig): ChannelDecode[];
  decodePcmWithPriors(samples: Float32Array | ArrayLike<number>, sampleRate: number, config?: MorseConfig, priors?: MorsePriors): DecodeResult;
  stream(sampleRate: number, config?: MorseConfig, priors?: MorsePriors): MorseStream;
  resume(sampleRate: number, snapshot: SessionState | string, options?: { config?: MorseConfig; elapsedS?: number; halfLifeS?: number }): MorseStream;
}

export class MorseStream {
  readonly sampleRate: number;
  /** Text of all final segments. */
  readonly finalText: string;
  /** Provisional segments, seg -> text. */
  readonly segments: Map<number, string>;
  /** Last meta event. */
  readonly meta?: Extract<StreamEvent, { kind: "meta" }>;
  push(samples: Float32Array | ArrayLike<number>): StreamEvent[];
  flush(): StreamEvent[];
  /** Final text followed by the provisional segments. */
  readonly text: string;
  nativeText(): string;
  snapshot(options?: { textContext?: boolean }): SessionState;
  close(): void;
  [Symbol.dispose](): void;
}

export default MorseDecoder;
