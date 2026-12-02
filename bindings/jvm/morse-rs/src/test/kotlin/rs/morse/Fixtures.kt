package rs.morse

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.Paths
import kotlin.math.PI
import kotlin.math.round
import kotlin.math.sin

/**
 * The synthetic fixtures every binding tests on (bindings/core, written by
 * `cargo run -p morse-bind --features fixtures --example fixtures -- DIR`;
 * Gradle's `fixtures` task does that). Directory: system property
 * `morse.fixtures`.
 */
data class Fixture(
    val name: String,
    val sr: Int,
    val wpm: Double,
    val text: String,
    val gapEnds: List<Double>,
    val wavPath: Path,
    val samples: FloatArray,
)

object Fixtures {
    const val TEXT = "PARIS CQ DE W1ABC K"
    const val WARM_S = 3.0
    const val MAX_LATENCY_S = 0.2
    const val COLD_LATENCY_S = 3.0

    @JvmStatic
    val repo: Path = Paths.get(System.getProperty("morse.repo") ?: "../..")

    @JvmStatic
    val all: List<Fixture> by lazy {
        val dir = Paths.get(System.getProperty("morse.fixtures") ?: error("system property morse.fixtures is not set"))
        @Suppress("UNCHECKED_CAST")
        val items = Json(Files.readString(dir.resolve("fixtures.json"))).parse() as List<Map<String, Any?>>
        items.map { f ->
            val raw = ByteBuffer.wrap(Files.readAllBytes(dir.resolve(f["f32"] as String))).order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer()
            val samples = FloatArray(raw.remaining()).also { raw.get(it) }
            @Suppress("UNCHECKED_CAST")
            Fixture(
                name = f["name"] as String,
                sr = (f["sr"] as Double).toInt(),
                wpm = f["wpm"] as Double,
                text = f["text"] as String,
                gapEnds = f["gap_ends"] as List<Double>,
                wavPath = dir.resolve(f["wav"] as String),
                samples = samples,
            )
        }
    }

    @JvmStatic
    fun get(name: String): Fixture = all.first { it.name == name }

    const val RU_TEXT = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ К РЕКЕ"
    private val RU_CODES = mapOf(
        'А' to ".-", 'В' to ".--", 'Д' to "-..", 'Е' to ".", 'З' to "--..", 'И' to "..", 'К' to "-.-", 'Л' to ".-..",
        'М' to "--", 'Н' to "-.", 'О' to "---", 'П' to ".--.", 'Р' to ".-.", 'Т' to "-", 'У' to "..-", 'Ш' to "----", 'Ы' to "-.--",
    )

    /** Clean 700 Hz keying of [RU_TEXT] (ITU Cyrillic codes), as in the Python tests. */
    @JvmStatic
    fun renderRu(sr: Int = 8000, wpm: Int = 20): FloatArray {
        val u = round(1.2 / wpm * sr).toInt()
        val key = ArrayList<Int>()
        repeat(sr / 2) { key += 0 }
        for (w in RU_TEXT.split(" ")) {
            for (ch in w) {
                for (el in RU_CODES.getValue(ch)) {
                    repeat(if (el == '.') u else 3 * u) { key += 1 }
                    repeat(u) { key += 0 }
                }
                repeat(2 * u) { key += 0 }
            }
            repeat(4 * u) { key += 0 }
        }
        repeat(sr / 2) { key += 0 }
        return FloatArray(key.size) { i -> (0.5 * key[i] * sin(2 * PI * 700 * i / sr)).toFloat() }
    }
}

/** Just enough JSON for fixtures.json (numbers come back as Double). */
private class Json(private val s: String) {
    private var i = 0

    fun parse(): Any? = value().also { ws(); require(i == s.length) { "trailing data at $i" } }

    private fun ws() {
        while (i < s.length && s[i].isWhitespace()) i++
    }

    private fun value(): Any? {
        ws()
        return when (val c = s[i]) {
            '{' -> obj()
            '[' -> arr()
            '"' -> str()
            't' -> { i += 4; true }
            'f' -> { i += 5; false }
            'n' -> { i += 4; null }
            else -> {
                val st = i
                while (i < s.length && (s[i].isDigit() || s[i] in "+-.eE")) i++
                require(i > st) { "unexpected '$c' at $st" }
                s.substring(st, i).toDouble()
            }
        }
    }

    private fun obj(): Map<String, Any?> {
        i++
        val m = LinkedHashMap<String, Any?>()
        ws()
        if (s[i] == '}') {
            i++
            return m
        }
        do {
            ws()
            val k = str()
            ws()
            require(s[i++] == ':')
            m[k] = value()
            ws()
        } while (s[i++] == ',')
        require(s[i - 1] == '}')
        return m
    }

    private fun arr(): List<Any?> {
        i++
        val a = ArrayList<Any?>()
        ws()
        if (s[i] == ']') {
            i++
            return a
        }
        do {
            a += value()
            ws()
        } while (s[i++] == ',')
        require(s[i - 1] == ']')
        return a
    }

    private fun str(): String {
        require(s[i++] == '"')
        val b = StringBuilder()
        while (true) {
            val c = s[i++]
            when (c) {
                '"' -> return b.toString()
                '\\' -> when (val e = s[i++]) {
                    'n' -> b.append('\n')
                    't' -> b.append('\t')
                    'u' -> { b.append(s.substring(i, i + 4).toInt(16).toChar()); i += 4 }
                    else -> b.append(e)
                }
                else -> b.append(c)
            }
        }
    }
}
