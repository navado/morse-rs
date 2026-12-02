package rs.morse

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Minimal RIFF/WAVE reader: PCM integer and IEEE float, mixed to mono. */
internal object WavReader {
    private const val PCM = 1
    private const val FLOAT = 3
    private const val EXTENSIBLE = 0xFFFE

    fun read(bytes: ByteArray, name: String): Wav {
        fun bad(why: String): Nothing = throw MorseException(ErrorKind.IO, "$name: $why")
        val b = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        if (bytes.size < 12 || tag(b, 0) != "RIFF" || tag(b, 8) != "WAVE") bad("not a RIFF/WAVE file")
        var pos = 12
        var format = -1
        var channels = 0
        var rate = 0
        var bits = 0
        var dataStart = -1
        var dataLen = 0
        while (pos + 8 <= bytes.size) {
            val id = tag(b, pos)
            val size = b.getInt(pos + 4).toLong() and 0xFFFFFFFFL
            val body = pos + 8
            val len = minOf(size, (bytes.size - body).toLong()).toInt()
            when (id) {
                "fmt " -> {
                    if (len < 16) bad("short fmt chunk")
                    format = b.getShort(body).toInt() and 0xFFFF
                    channels = b.getShort(body + 2).toInt() and 0xFFFF
                    rate = b.getInt(body + 4)
                    bits = b.getShort(body + 14).toInt() and 0xFFFF
                    if (format == EXTENSIBLE) {
                        if (len < 26) bad("short extensible fmt chunk")
                        format = b.getShort(body + 24).toInt() and 0xFFFF
                    }
                }
                "data" -> {
                    dataStart = body
                    dataLen = len
                }
            }
            if (dataStart >= 0 && format >= 0) break
            pos = body + len + (len and 1)
        }
        if (format < 0) bad("no fmt chunk")
        if (dataStart < 0) bad("no data chunk")
        if (channels < 1) bad("no channels")
        if (rate <= 0) bad("invalid sample rate $rate")
        val ok = (format == PCM && bits in setOf(8, 16, 24, 32)) || (format == FLOAT && bits in setOf(32, 64))
        if (!ok) bad("unsupported format $format with $bits bits")
        val width = bits / 8
        val frames = dataLen / (width * channels)
        val out = FloatArray(frames)
        var p = dataStart
        for (i in 0 until frames) {
            var sum = 0.0
            repeat(channels) {
                sum += when {
                    format == FLOAT && bits == 32 -> b.getFloat(p).toDouble()
                    format == FLOAT -> b.getDouble(p)
                    bits == 8 -> ((bytes[p].toInt() and 0xFF) - 128) / 128.0
                    bits == 16 -> b.getShort(p) / 32768.0
                    bits == 24 -> ((bytes[p].toInt() and 0xFF) or ((bytes[p + 1].toInt() and 0xFF) shl 8) or (bytes[p + 2].toInt() shl 16)) / 8388608.0
                    else -> b.getInt(p) / 2147483648.0
                }
                p += width
            }
            out[i] = (sum / channels).toFloat()
        }
        return Wav(out, rate)
    }

    private fun tag(b: ByteBuffer, at: Int): String =
        String(CharArray(4) { (b.get(at + it).toInt() and 0xFF).toChar() })
}
