package rs.morse

import uniffi.morse_uniffi.StreamDecoder

/**
 * Streaming decoder. Feed mono PCM in chunks (for example 20 ms) with
 * [push] and show the events; [flush] at the end of input.
 *
 * Calls are serialised by the native side, so a stream may be shared
 * between threads, but feed it from one audio thread for meaningful stream
 * time. A call that hits a bug in the native decoder (a caught panic)
 * throws [MorseException] with [ErrorKind.INTERNAL] and poisons the stream:
 * every later call throws the same kind; close it and open a new one.
 * A stream follows one carrier: a `channels` setting other than the
 * default is a [ErrorKind.CONFIG] error.
 * Close it (try-with-resources from Java, `use {}` from Kotlin) to
 * free the native decoder at once; an unclosed stream is freed when it is
 * garbage collected. Any call after [close] throws [IllegalStateException].
 */
class MorseStream private constructor(private val inner: StreamDecoder) : AutoCloseable {
    @Volatile
    private var closed = false

    /**
     * A new stream at [sampleRate] Hz (1000..384000). [configJson] may
     * include `pin_hz` to fix the carrier.
     */
    @JvmOverloads
    constructor(sampleRate: Int, configJson: String? = null) : this(open(sampleRate, configJson))

    companion object {
        private fun open(sampleRate: Int, configJson: String?): StreamDecoder {
            val sr = rate(sampleRate)
            return ffi { StreamDecoder(sr, configJson) }
        }

        /** A stream starting from manual priors (JSON, see [MorseRs.decodePcmWithPriors]). */
        @JvmStatic
        @JvmOverloads
        fun withPriors(sampleRate: Int, configJson: String? = null, priorsJson: String? = null): MorseStream {
            val sr = rate(sampleRate)
            return MorseStream(ffi { StreamDecoder.withPriors(sr, configJson, priorsJson) })
        }

        /**
         * A stream resuming a [snapshot]; what it learned fades with the
         * time since the snapshot was taken (half-life [halfLifeS], `null`:
         * 600 s).
         */
        @JvmStatic
        @JvmOverloads
        fun resume(sampleRate: Int, configJson: String?, snapshotJson: String, halfLifeS: Double? = null): MorseStream {
            val sr = rate(sampleRate)
            return MorseStream(ffi { StreamDecoder.resume(sr, configJson, snapshotJson, halfLifeS) })
        }
    }

    private fun live(): StreamDecoder {
        check(!closed) { "stream is closed" }
        return inner
    }

    /** Feed samples; returns the events since the last call. */
    fun push(samples: FloatArray): List<StreamEvent> = ffi { live().push(samples.asList()).toFacade() }

    /** Feed `samples[offset until offset + length]`; returns the events since the last call. */
    fun push(samples: FloatArray, offset: Int, length: Int): List<StreamEvent> {
        if (offset < 0 || length < 0 || offset > samples.size - length) {
            throw IndexOutOfBoundsException("offset $offset, length $length, array size ${samples.size}")
        }
        return ffi { live().push(samples.asList().subList(offset, offset + length)).toFacade() }
    }

    /** End of input: finalise everything (stream time continues). */
    fun flush(): List<StreamEvent> = ffi { live().flush().toFacade() }

    /** Final text followed by the provisional segments. */
    fun text(): String = ffi { live().text() }

    /**
     * What the decoder has learned, as a versioned JSON snapshot (no
     * audio); `textContext = false` leaves the decoded characters out.
     */
    @JvmOverloads
    fun snapshot(textContext: Boolean = true): String = ffi { live().snapshot(textContext) }

    /** Sample rate in Hz. */
    fun sampleRate(): Int = ffi { live().sampleRate().toInt() }

    /** Frees the native decoder. Closing twice is allowed. */
    @Synchronized
    override fun close() {
        if (!closed) {
            closed = true
            inner.close()
        }
    }
}
