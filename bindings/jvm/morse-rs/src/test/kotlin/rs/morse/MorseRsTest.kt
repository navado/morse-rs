package rs.morse

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.ValueSource
import java.nio.file.Files
import java.util.TreeMap
import java.util.concurrent.Executors
import kotlin.math.abs
import rs.morse.Fixtures.TEXT

class MorseRsTest {
    @Test
    fun versionAndDefaults() {
        assertEquals(2, MorseRs.version().count { it == '.' })
        assertTrue(MorseRs.defaultConfigJson().contains("\"decoder\""))
    }

    @Test
    fun batchDecode() {
        for (f in Fixtures.all) {
            val r = MorseRs.decodeWav(f.wavPath)
            assertEquals(TEXT, r.text, f.name)
            assertEquals("ok", r.status)
            assertTrue(abs(r.wpm!! - f.wpm) < 2, "wpm ${r.wpm} for ${f.name}")
            assertTrue(r.json.contains("\"text\":\"$TEXT\""))
            val p = MorseRs.decodePcm(f.samples, f.sr, """{"beam":16}""")
            assertEquals(TEXT, p.text)
            assertEquals(".--.", p.raw[0])
        }
    }

    @Test
    fun readWavMatchesTheRawSamples() {
        val f = Fixtures.get("paris_20wpm_clean")
        val w = MorseRs.readWav(f.wavPath)
        assertEquals(f.sr, w.sampleRate)
        assertEquals(f.samples.size, w.samples.size)
        // the WAV is 16-bit
        for (i in f.samples.indices) assertTrue(abs(f.samples[i] - w.samples[i]) < 1e-3f, "sample $i")
        assertEquals(TEXT, MorseRs.decodePcm(w.samples, w.sampleRate).text)
    }

    /** The host contract of [StreamEvent], fed 20 ms chunks. */
    @Test
    fun streamContractMatchesBatch() {
        for (f in Fixtures.all) {
            val batch = MorseRs.decodePcm(f.samples, f.sr).text
            MorseStream(f.sr, """{"pin_hz":700}""").use { d ->
                assertEquals(f.sr, d.sampleRate())
                val evs = ArrayList<StreamEvent>()
                val chunk = f.sr / 50
                for (i in f.samples.indices step chunk) evs += d.push(f.samples, i, minOf(chunk, f.samples.size - i))
                evs += d.flush()
                val shown = TreeMap<Long, String>()
                val final = StringBuilder()
                for (e in evs) when (e) {
                    is StreamEvent.Partial -> shown[e.seg] = e.text
                    is StreamEvent.Revise -> if (e.text.isEmpty()) shown.remove(e.seg) else shown[e.seg] = e.text
                    is StreamEvent.Final -> {
                        shown.remove(e.seg)
                        final.append(e.text)
                    }
                    else -> {}
                }
                assertEquals(TEXT, final.toString(), f.name)
                assertEquals(batch, final.toString())
                assertEquals(TEXT, d.text())
                assertTrue(shown.isEmpty())
                assertTrue(evs.any { it is StreamEvent.Meta })
                assertTrue(evs.any { it.kind == StreamEvent.Kind.PARTIAL })
            }
        }
    }

    /**
     * Same rule as crates/morse-decoder/tests/stream_latency.rs and the other
     * bindings: once warm (letter gap after 3 s), each letter is shown within
     * 200 ms of its letter gap closing. 10 ms chunks.
     */
    @ParameterizedTest
    @ValueSource(strings = ["paris_20wpm_clean", "paris_40wpm_clean", "paris_20wpm_12db"])
    fun streamLatencyWithin200ms(name: String) {
        val f = Fixtures.get(name)
        val letters = TEXT.replace(" ", "")
        val first = arrayOfNulls<Double>(letters.length)
        MorseStream(f.sr).use { d ->
            val chunk = f.sr / 100
            for (i in f.samples.indices step chunk) {
                val n = minOf(chunk, f.samples.size - i)
                d.push(f.samples, i, n)
                val t = (i + n).toDouble() / f.sr
                val shown = d.text().replace(" ", "")
                for (k in letters.indices) {
                    if (first[k] == null && shown.length > k && shown.substring(0, k + 1) == letters.substring(0, k + 1)) first[k] = t
                }
            }
        }
        assertTrue(first.all { it != null }, first.toList().toString())
        val lat = first.indices.map { first[it]!! - f.gapEnds[it] to f.gapEnds[it] }
        val warm = lat.filter { it.second >= Fixtures.WARM_S }.maxOf { it.first }
        val cold = lat.filter { it.second < Fixtures.WARM_S }.maxOf { it.first }
        println("jvm $name: warm max ${"%.0f".format(warm * 1e3)} ms, cold max ${"%.0f".format(cold * 1e3)} ms")
        assertTrue(warm <= Fixtures.MAX_LATENCY_S && cold <= Fixtures.COLD_LATENCY_S, lat.toString())
    }

    @Test
    fun snapshotResumeAndPriors() {
        val f = Fixtures.get("paris_20wpm_clean")
        val snap = MorseStream(f.sr).use { d ->
            d.push(f.samples)
            d.flush()
            d.snapshot()
        }
        assertTrue(snap.contains("\"version\":1"), snap.take(200))
        MorseStream.resume(f.sr, null, snap).use { r ->
            r.push(f.samples)
            r.flush()
            assertEquals(TEXT, r.text())
        }
        MorseStream.resume(f.sr, null, snap, 120.0).use { assertEquals(f.sr, it.sampleRate()) }
        val p = MorseRs.priorsFromSnapshot(snap, 0.0)
        assertEquals(TEXT, MorseRs.decodePcmWithPriors(f.samples, f.sr, null, p).text)
        MorseStream.withPriors(f.sr, null, """{"wpm":${f.wpm},"carrier_hz":700}""").use { m ->
            m.push(f.samples)
            m.flush()
            assertEquals(TEXT, m.text())
        }
        val noText = MorseStream(f.sr).use { d ->
            d.push(f.samples)
            d.snapshot(false)
        }
        assertTrue(noText.isNotEmpty())
        val e = assertThrows<MorseException> { MorseStream.resume(f.sr, null, """{"version": 9, "header": {}}""") }
        assertEquals(ErrorKind.CONFIG, e.kind)
    }

    @Test
    fun errors() {
        val c = assertThrows<MorseException> { MorseRs.decodePcm(FloatArray(10), 8000, """{"bogus":1}""") }
        assertEquals(ErrorKind.CONFIG, c.kind)
        assertTrue(c.message!!.contains("bogus"), c.message)
        val io = assertThrows<MorseException> { MorseRs.decodeWav("/nonexistent.wav") }
        assertEquals(ErrorKind.IO, io.kind)
        assertEquals(ErrorKind.CONFIG, assertThrows<MorseException> { MorseStream(8000, "[1]") }.kind)
        assertEquals(ErrorKind.IO, assertThrows<MorseException> { MorseRs.readWav("/nonexistent.wav") }.kind)
        assertEquals(ErrorKind.IO, assertThrows<MorseException> { MorseRs.loadPack(Fixtures.repo.resolve("packs/none.mpk")) }.kind)
        val notWav = Files.createTempFile("morse", ".wav")
        try {
            Files.write(notWav, ByteArray(100))
            assertEquals(ErrorKind.IO, assertThrows<MorseException> { MorseRs.readWav(notWav) }.kind)
            assertEquals(ErrorKind.IO, assertThrows<MorseException> { MorseRs.decodeWav(notWav) }.kind)
        } finally {
            Files.delete(notWav)
        }
    }

    @Test
    fun sampleRates() {
        for (sr in intArrayOf(-1, -8000, Int.MIN_VALUE)) {
            assertThrows<IllegalArgumentException> { MorseStream(sr) }
            assertThrows<IllegalArgumentException> { MorseRs.decodePcm(FloatArray(10), sr) }
            assertThrows<IllegalArgumentException> { MorseStream.withPriors(sr) }
            assertThrows<IllegalArgumentException> { MorseStream.resume(sr, null, "{}") }
        }
        for (sr in intArrayOf(0, 100, 999, 384001, Int.MAX_VALUE)) {
            val e = assertThrows<MorseException> { MorseStream(sr) }
            assertTrue(e.message!!.contains("sample rate"), e.message)
            assertThrows<MorseException> { MorseRs.decodePcm(FloatArray(10), sr) }
        }
        assertTrue(assertThrows<MorseException> { MorseRs.decodePcm(FloatArray(10), 8000, """{"smooth_stages": 1000000000}""") }.message!!.contains("out of range"))
        assertTrue(assertThrows<MorseException> { MorseStream(8000, """{"pin_hz": 1e9}""") }.message!!.contains("pin_hz"))
    }

    @Test
    fun badSamplesGiveSaneResults() {
        val nan = FloatArray(8000) { Float.NaN }
        assertEquals("no_signal", MorseRs.decodePcm(nan, 8000).status)
        val inf = FloatArray(8000) { if (it % 2 == 0) Float.POSITIVE_INFINITY else Float.NEGATIVE_INFINITY }
        assertNotNull(MorseRs.decodePcm(inf, 8000).status)
        assertNotNull(MorseRs.decodePcm(FloatArray(0), 8000).status)
        assertNotNull(MorseRs.decodePcm(FloatArray(1) { Float.MAX_VALUE }, 8000).status)
        // NaN in the middle of a clean signal is counted as 0
        val f = Fixtures.get("paris_20wpm_clean")
        val holed = f.samples.copyOf().also { it[it.size / 2] = Float.NaN }
        assertEquals(TEXT, MorseRs.decodePcm(holed, f.sr).text)
        MorseStream(8000).use { d ->
            d.push(nan)
            d.push(inf)
            d.push(FloatArray(0))
            d.flush()
            assertEquals("", d.text())
            assertThrows<IndexOutOfBoundsException> { d.push(FloatArray(4), 2, 3) }
            assertThrows<IndexOutOfBoundsException> { d.push(FloatArray(4), -1, 1) }
        }
    }

    @Test
    fun decodeChannelsAndTheChannelsKey() {
        val f = Fixtures.get("paris_20wpm_clean")
        val all = MorseRs.decodeChannels(f.samples, f.sr)
        assertTrue(all.isNotEmpty())
        val c = all.first()
        assertEquals(0, c.id)
        assertTrue(abs(c.freqHz - 700f) < 10f, "$c")
        assertTrue(c.freqLoHz <= c.freqHiHz)
        assertEquals(TEXT, c.result.text)
        assertEquals(1, MorseRs.decodeChannels(f.samples, f.sr, """{"channels":"strongest"}""").size)
        assertTrue(MorseRs.decodeChannels(FloatArray(0), 8000).isEmpty())
        val e = assertThrows<MorseException> { MorseRs.decodePcm(f.samples, f.sr, """{"channels":"strongest"}""") }
        assertEquals(ErrorKind.CONFIG, e.kind)
        assertTrue(e.message!!.contains("MorseRs.decodeChannels"), e.message)
        assertEquals(ErrorKind.CONFIG, assertThrows<MorseException> { MorseStream(f.sr, """{"channels":"strongest"}""") }.kind)
        assertEquals(TEXT, MorseRs.decodePcm(f.samples, f.sr, """{"channels":"all"}""").text)
        // decodeFile and decodeWav are the same call
        assertEquals(MorseRs.decodeWav(f.wavPath), MorseRs.decodeFile(f.wavPath))
    }

    @Test
    fun codeEventsAreTyped() {
        val f = Fixtures.get("paris_20wpm_clean")
        val evs = ArrayList<StreamEvent>()
        MorseStream(f.sr, """{"codes":["ham"]}""").use { d ->
            for (i in f.samples.indices step 800) evs += d.push(f.samples, i, minOf(800, f.samples.size - i))
            evs += d.flush()
        }
        val codes = evs.filterIsInstance<StreamEvent.Code>().map { it.token }
        assertTrue(evs.filterIsInstance<StreamEvent.Code>().all { it.kind == StreamEvent.Kind.CODE })
        val call = codes.firstOrNull { it.text == "W1ABC" }
        assertNotNull(call, "$codes")
        assertEquals("callsign", call!!.kind)
        assertEquals("United States", call.value)
        assertTrue(call.endS > call.startS && call.pack.isNotEmpty() && call.meaning.isNotEmpty(), "$call")
        assertTrue(codes.any { it.text == "CQ" }, "$codes")
        assertTrue(evs.none { it is StreamEvent.Other }, "$evs")
    }

    @Test
    fun closedStreamRefusesCalls() {
        val d = MorseStream(8000)
        d.close()
        d.close()
        assertThrows<IllegalStateException> { d.push(FloatArray(10)) }
        assertThrows<IllegalStateException> { d.text() }
        assertThrows<IllegalStateException> { d.snapshot() }
    }

    @Test
    fun loadPackAndDecodeRussian() {
        val ru = Files.readAllBytes(Fixtures.repo.resolve("packs/ru.mpk"))
        val p = MorseRs.loadPack(ru)
        assertEquals("ru", p.id)
        assertEquals("ru", p.lang)
        assertEquals(p, MorseRs.loadPack(Fixtures.repo.resolve("packs/ru.mpk")))
        assertEquals("en", MorseRs.loadedPacks().first().id)
        assertTrue(MorseRs.loadedPacks().any { it.id == "ru" })
        assertEquals(Fixtures.RU_TEXT, MorseRs.decodePcm(Fixtures.renderRu(), 8000, """{"packs":["ru"]}""").text)
        assertEquals(ErrorKind.CONFIG, assertThrows<MorseException> { MorseRs.loadPack(ByteArray(37)) }.kind)
        assertEquals(ErrorKind.CONFIG, assertThrows<MorseException> { MorseRs.loadPack(ByteArray(0)) }.kind)
    }

    @Test
    fun streamsOnSeveralThreads() {
        val f = Fixtures.get("paris_40wpm_clean")
        val pool = Executors.newFixedThreadPool(4)
        try {
            val jobs = (1..4).map {
                pool.submit<String> {
                    MorseStream(f.sr).use { d ->
                        d.push(f.samples)
                        d.flush()
                        d.text()
                    }
                }
            }
            for (j in jobs) assertEquals(TEXT, j.get())
            // one stream shared by two threads: the native side serialises calls
            MorseStream(f.sr).use { d ->
                val chunk = f.sr / 50
                val feeders = (0 until 2).map { t ->
                    pool.submit { for (i in t * chunk until f.samples.size step 2 * chunk) d.push(FloatArray(minOf(chunk, f.samples.size - i))) }
                }
                feeders.forEach { it.get() }
                d.flush()
                assertEquals("", d.text())
            }
        } finally {
            pool.shutdown()
        }
    }
}
