package rs.morse

/** Why a call failed. */
enum class ErrorKind {
    /** Invalid configuration, priors, snapshot, pack or sample rate. */
    CONFIG,

    /** A file could not be read or decoded. */
    IO,

    /** A bug inside the native decoder (a caught Rust panic). */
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
    enum class Kind { PARTIAL, REVISE, FINAL, META, OTHER }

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
