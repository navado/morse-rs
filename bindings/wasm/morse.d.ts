export type Status = "ok" | "no_signal" | "low_confidence";

export interface DecodeResult {
  text: string;
  /** Code groups as sent, e.g. [".-", "-...", " "]; " " marks a word break. */
  raw: string[];
  carrier_hz: number | null;
  wpm: number | null;
  snr_db: number | null;
  timing_misfit: number | null;
  status: Status;
}

export type StreamEvent =
  | { kind: "partial"; seg: number; text: string; raw: string; start_s: number; end_s: number }
  | { kind: "revise"; seg: number; text: string; raw: string }
  | { kind: "final"; seg: number; text: string; raw: string }
  | { kind: "meta"; status: Status; carrier_hz: number | null; wpm: number | null; snr_db: number | null };

/**
 * Decoder settings. Flat decoder keys (`beam`, `lm_weight`, `channels`, ...),
 * stream keys (`history_s`, `analysis_hop_s`, ...) or `decoder: {...}`;
 * `pin_hz` pins a stream to one carrier. Unknown keys throw. See
 * `MorseDecoder.defaultConfig()` for every key.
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
  defaultConfig(): Record<string, unknown>;
  decodePcm(samples: Float32Array | ArrayLike<number>, sampleRate: number, config?: MorseConfig): DecodeResult;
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
