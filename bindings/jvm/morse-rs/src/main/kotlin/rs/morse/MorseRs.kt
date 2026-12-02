package rs.morse

import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.Paths
import uniffi.morse_uniffi.decodeFile as ffiDecodeFile
import uniffi.morse_uniffi.decodePcm as ffiDecodePcm
import uniffi.morse_uniffi.decodePcmWithPriors as ffiDecodePcmWithPriors
import uniffi.morse_uniffi.defaultConfigJson as ffiDefaultConfigJson
import uniffi.morse_uniffi.loadPack as ffiLoadPack
import uniffi.morse_uniffi.loadedPacks as ffiLoadedPacks
import uniffi.morse_uniffi.priorsFromSnapshot as ffiPriorsFromSnapshot
import uniffi.morse_uniffi.version as ffiVersion

/**
 * Batch decoding, language packs and helpers. Every method is static from
 * Java (`MorseRs.decodePcm(samples, 8000)`).
 *
 * Configurations are JSON object strings merged over the defaults
 * ([defaultConfigJson]); `null` means the defaults. Errors from the decoder
 * are [MorseException]s.
 */
object MorseRs {
    /** Library version, e.g. `0.1.0`. */
    @JvmStatic
    fun version(): String = ffiVersion()

    /** Default configuration as JSON (stream keys, decoder keys under `decoder`). */
    @JvmStatic
    fun defaultConfigJson(): String = ffiDefaultConfigJson()

    /**
     * Batch-decode mono PCM (floats, nominally -1..1) at [sampleRate] Hz
     * (1000..384000). NaN and infinite samples count as 0.
     */
    @JvmStatic
    @JvmOverloads
    fun decodePcm(samples: FloatArray, sampleRate: Int, configJson: String? = null): DecodeResult {
        val sr = rate(sampleRate)
        return ffi { ffiDecodePcm(samples.asList(), sr, configJson).toFacade() }
    }

    /**
     * Batch-decode mono PCM with manual priors (JSON object: `wpm`,
     * `carrier_hz`, `alphabet`, `packs`, `polarity`, `front_end`, `weight`).
     */
    @JvmStatic
    @JvmOverloads
    fun decodePcmWithPriors(samples: FloatArray, sampleRate: Int, configJson: String? = null, priorsJson: String? = null): DecodeResult {
        val sr = rate(sampleRate)
        return ffi { ffiDecodePcmWithPriors(samples.asList(), sr, configJson, priorsJson).toFacade() }
    }

    /** Batch-decode a WAV file (read by the native library). */
    @JvmStatic
    @JvmOverloads
    fun decodeWav(path: Path, configJson: String? = null): DecodeResult =
        ffi { ffiDecodeFile(path.toString(), configJson).toFacade() }

    /** Batch-decode a WAV file (read by the native library). */
    @JvmStatic
    @JvmOverloads
    fun decodeWav(path: String, configJson: String? = null): DecodeResult = decodeWav(Paths.get(path), configJson)

    /**
     * Priors (JSON) that a [MorseStream.snapshot] gives [elapsedS] seconds
     * after it was taken (`null`: by the wall clock), with half-life
     * [halfLifeS] (`null`: 600 s). Pass them to [decodePcmWithPriors].
     */
    @JvmStatic
    @JvmOverloads
    fun priorsFromSnapshot(snapshotJson: String, elapsedS: Double? = null, halfLifeS: Double? = null): String =
        ffi { ffiPriorsFromSnapshot(snapshotJson, elapsedS, halfLifeS) }

    /**
     * Load a language pack from `.mpk` bytes (only `en` is built in; ship the
     * files you need from the repository's `packs/`). Name its id in a
     * config's `packs` afterwards. Loading the same pack again is free.
     */
    @JvmStatic
    fun loadPack(bytes: ByteArray): PackInfo = ffi { ffiLoadPack(bytes).toFacade() }

    /** Load a language pack from an `.mpk` file (unreadable: [MorseException] with [ErrorKind.IO]). */
    @JvmStatic
    fun loadPack(path: Path): PackInfo = loadPack(readBytes(path))

    /** Every loaded language pack, the built-in `en` first. */
    @JvmStatic
    fun loadedPacks(): List<PackInfo> = ffiLoadedPacks().map { it.toFacade() }

    /**
     * Read a WAV file into mono floats, for streaming or [decodePcm]. PCM 8,
     * 16, 24 and 32 bit and IEEE float 32/64 bit; channels are averaged.
     * Malformed or unsupported files raise [MorseException] with
     * [ErrorKind.IO].
     */
    @JvmStatic
    fun readWav(path: Path): Wav = WavReader.read(readBytes(path), path.toString())

    /** Read a WAV file into mono floats (see the [Path] overload). */
    @JvmStatic
    fun readWav(path: String): Wav = readWav(Paths.get(path))

    private fun readBytes(path: Path): ByteArray =
        try {
            Files.readAllBytes(path)
        } catch (e: java.io.IOException) {
            throw MorseException(ErrorKind.IO, "$path: ${e.message ?: e.javaClass.simpleName}", e)
        }
}
