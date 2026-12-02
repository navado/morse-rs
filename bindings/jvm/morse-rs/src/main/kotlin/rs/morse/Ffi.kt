package rs.morse

import uniffi.morse_uniffi.InternalException
import uniffi.morse_uniffi.MorseException as FfiError
import uniffi.morse_uniffi.ChannelDecode as FfiChannel
import uniffi.morse_uniffi.DecodeResult as FfiResult
import uniffi.morse_uniffi.TokenInfo as FfiToken
import uniffi.morse_uniffi.PackInfo as FfiPack
import uniffi.morse_uniffi.StreamEvent as FfiEvent

// Conversions between the generated UniFFI types (package uniffi.morse_uniffi,
// unsigned Kotlin integers) and the facade types.

internal inline fun <T> ffi(block: () -> T): T =
    try {
        block()
    } catch (e: FfiError.Config) {
        throw MorseException(ErrorKind.CONFIG, e.msg, e)
    } catch (e: FfiError.Io) {
        throw MorseException(ErrorKind.IO, e.msg, e)
    } catch (e: FfiError.Internal) {
        throw MorseException(ErrorKind.INTERNAL, e.msg, e)
    } catch (e: InternalException) {
        throw MorseException(ErrorKind.INTERNAL, e.message ?: "internal error", e)
    }

internal fun rate(sampleRate: Int): UInt {
    require(sampleRate >= 0) { "sample rate must not be negative: $sampleRate" }
    return sampleRate.toUInt()
}

internal fun FfiResult.toFacade() = DecodeResult(text, raw, carrierHz, wpm, snrDb, timingMisfit, status, json)

internal fun FfiPack.toFacade() = PackInfo(id, name, lang, table)

internal fun FfiToken.toFacade() = TokenInfo(text, startS, endS, pack, kind, meaning, value)

internal fun FfiChannel.toFacade() = ChannelDecode(id.toInt(), freqHz, snrDb, freqLoHz, freqHiHz, result.toFacade())

internal fun FfiEvent.toFacade(): StreamEvent = when (this) {
    is FfiEvent.Partial -> StreamEvent.Partial(seg.toLong(), text, raw, startS, endS)
    is FfiEvent.Revise -> StreamEvent.Revise(seg.toLong(), text, raw)
    is FfiEvent.Final -> StreamEvent.Final(seg.toLong(), text, raw)
    is FfiEvent.Meta -> StreamEvent.Meta(status, carrierHz, wpm, snrDb)
    is FfiEvent.Code -> StreamEvent.Code(token.toFacade())
    is FfiEvent.Other -> StreamEvent.Other(json)
}

internal fun List<FfiEvent>.toFacade(): List<StreamEvent> = map { it.toFacade() }
