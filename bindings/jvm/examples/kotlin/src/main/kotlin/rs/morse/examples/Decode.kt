// Decode a WAV file in batch, then stream its samples in 20 ms chunks and
// print the events as they come.
//
//   ./gradlew :examples:kotlin:run --args="clip.wav '{\"beam\":16}'"
package rs.morse.examples

import java.util.Locale
import kotlin.system.exitProcess
import rs.morse.MorseException
import rs.morse.MorseRs
import rs.morse.MorseStream
import rs.morse.StreamEvent

fun main(args: Array<String>) {
    if (args.isEmpty()) {
        System.err.println("usage: decode file.wav [config.json]")
        exitProcess(2)
    }
    val path = args[0]
    val config = args.getOrNull(1)
    println("morse ${MorseRs.version()}")
    try {
        val r = MorseRs.decodeFile(path, config)
        println("batch: ${r.text} (wpm ${r.wpm}, carrier ${r.carrierHz} Hz, status ${r.status})")

        val wav = MorseRs.readWav(path)
        val chunk = wav.sampleRate / 50 // 20 ms
        MorseStream(wav.sampleRate, config).use { s ->
            for (i in wav.samples.indices step chunk) {
                val t = (i + chunk).coerceAtMost(wav.samples.size).toDouble() / wav.sampleRate
                s.push(wav.samples, i, minOf(chunk, wav.samples.size - i)).forEach { show(t, it) }
            }
            s.flush().forEach { show(wav.durationS, it) }
            println("stream text: ${s.text()}")
        }
    } catch (e: MorseException) {
        System.err.println("error (${e.kind}): ${e.message}")
        exitProcess(1)
    }
}

private fun show(t: Double, e: StreamEvent) {
    val at = String.format(Locale.ROOT, "%6.2f s", t)
    when (e) {
        is StreamEvent.Partial -> println("$at partial #${e.seg} '${e.text}' ${e.raw}")
        is StreamEvent.Revise -> println("$at revise  #${e.seg} '${e.text}' ${e.raw}")
        is StreamEvent.Final -> println("$at final   #${e.seg} '${e.text}'")
        is StreamEvent.Meta -> println("$at meta     ${e.status} wpm ${e.wpm} carrier ${e.carrierHz} Hz snr ${e.snrDb} dB")
        is StreamEvent.Code -> println("$at code     ${e.token.text}: ${e.token.meaning} (${e.token.pack})")
        is StreamEvent.Other -> println("$at other    ${e.json}")
    }
}
