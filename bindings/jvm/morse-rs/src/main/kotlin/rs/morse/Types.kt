package rs.morse

/** Why a call failed. */
enum class ErrorKind {
    /** Invalid configuration, priors, snapshot, pack or sample rate. */
    CONFIG,

    /** A file could not be read or decoded. */
    IO,

    /**
     * A bug inside the native decoder (a caught Rust panic). A [MorseStream]
     * that reported it is unusable: every later call fails with this kind.
     */
    INTERNAL,
}

/**
 * Error from the native decoder. Unchecked, so Java callers may catch it
 * where they like. Negative sample rates and other values the native
 * interface cannot represent raise [IllegalArgumentException] instead.
 */
class MorseException(val kind: ErrorKind, message: String, cause: Throwable? = null) : RuntimeException(message, cause)

/** Result of a batch decode. */
data class DecodeResult(
    val text: String,
    /** Code groups as sent, e.g. `[".--.", ".-", " "]`; `" "` is a word break. */
    val raw: List<String>,
    val carrierHz: Float?,
    val wpm: Float?,
    val snrDb: Float?,
    val timingMisfit: Float?,
    /** `ok`, `no_signal` or `low_confidence`. */
    val status: String,
    /** The full result as JSON (includes `segments`, `tokens` and fields added later). */
    val json: String,
)

/** One carrier of [MorseRs.decodeChannels]. */
data class ChannelDecode(
    /** Rank by strength, 0 = strongest. */
    val id: Int,
    /** Frequency where the long-term spectrum peaks, Hz. */
    val freqHz: Float,
    /** Peak over the spectral floor, dB. */
    val snrDb: Float,
    /** Lowest frequency of the drift track, Hz. */
    val freqLoHz: Float,
    /** Highest frequency of the drift track, Hz. */
    val freqHiHz: Float,
    /** What the carrier says. */
    val result: DecodeResult,
)

/** A code token recognised by the active code packs (`codes`). */
data class TokenInfo(
    /** The word as decoded. */
    val text: String,
    val startS: Double,
    val endS: Double,
    /** Code pack id, e.g. `"ham-q"`. */
    val pack: String,
    /** `q-code`, `abbreviation`, `procedure`, `callsign`, `number`, ... */
    val kind: String,
    /** Meaning in English. */
    val meaning: String,
    /** Normalised value, e.g. the digits of a cut number or a call sign's country. */
    val value: String?,
)

/** A loaded language pack. */
data class PackInfo(
    /** Id to name in a config's `packs`, e.g. `"ru"`. */
    val id: String,
    val name: String,
    /** BCP 47 language tag. */
    val lang: String,
    /** Code table id, e.g. `"cyrillic-ru"`. */
    val table: String,
)

/**
 * Streaming event. Host contract: keep the final text and a map
 * seg -> text of provisional segments; show the final text and then the map
 * values in seg order. [Partial] adds a segment, [Revise] replaces its text
 * (empty: removed), [Final] removes it and appends its text to the final text.
 */
sealed class StreamEvent {
    enum class Kind { PARTIAL, REVISE, FINAL, META, CODE, OTHER }

    abstract val kind: Kind

    data class Partial(val seg: Long, val text: String, val raw: String, val startS: Double, val endS: Double) : StreamEvent() {
        override val kind get() = Kind.PARTIAL
    }

    data class Revise(val seg: Long, val text: String, val raw: String) : StreamEvent() {
        override val kind get() = Kind.REVISE
    }

    data class Final(val seg: Long, val text: String, val raw: String) : StreamEvent() {
        override val kind get() = Kind.FINAL
    }

    /** Decoder state: `status`, and the carrier, speed and SNR once known. */
    data class Meta(val status: String, val carrierHz: Float?, val wpm: Float?, val snrDb: Float?) : StreamEvent() {
        override val kind get() = Kind.META
    }

    /** A final word recognised by the active code packs (`codes`), with its meaning. */
    data class Code(val token: TokenInfo) : StreamEvent() {
        override val kind get() = Kind.CODE
    }

    /** An event kind this binding does not know yet, as JSON. */
    data class Other(val json: String) : StreamEvent() {
        override val kind get() = Kind.OTHER
    }
}

/** Mono PCM read from a WAV file by [MorseRs.readWav]. */
class Wav(val samples: FloatArray, val sampleRate: Int) {
    /** Length in seconds. */
    val durationS: Double get() = samples.size.toDouble() / sampleRate
}
