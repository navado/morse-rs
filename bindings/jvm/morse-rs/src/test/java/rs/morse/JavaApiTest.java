package rs.morse;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.file.Files;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import org.junit.jupiter.api.Test;

/** The facade as Java code sees it: static calls, overloads, Long segment ids, checked-free errors. */
class JavaApiTest {
    private static final String TEXT = "PARIS CQ DE W1ABC K";

    @Test
    void batchAndStream() throws Exception {
        Fixture f = Fixtures.get("paris_20wpm_clean");
        assertTrue(MorseRs.version().matches("\\d+\\.\\d+\\.\\d+.*"));

        DecodeResult r = MorseRs.decodeWav(f.getWavPath().toString());
        assertEquals(TEXT, r.getText());
        assertEquals("ok", r.getStatus());
        assertEquals(TEXT, MorseRs.decodePcm(f.getSamples(), f.getSr()).getText());
        assertEquals(TEXT, MorseRs.decodePcm(f.getSamples(), f.getSr(), "{\"beam\":16}").getText());
        assertEquals(TEXT, MorseRs.decodeFile(f.getWavPath()).getText());
        assertEquals(TEXT, MorseRs.decodeChannels(f.getSamples(), f.getSr()).get(0).getResult().getText());

        Wav wav = MorseRs.readWav(f.getWavPath());
        StringBuilder fin = new StringBuilder();
        Map<Long, String> shown = new TreeMap<>();
        try (MorseStream s = new MorseStream(wav.getSampleRate())) {
            int chunk = wav.getSampleRate() / 50; // 20 ms
            float[] x = wav.getSamples();
            for (int i = 0; i < x.length; i += chunk) {
                apply(s.push(x, i, Math.min(chunk, x.length - i)), fin, shown);
            }
            apply(s.flush(), fin, shown);
            assertEquals(TEXT, s.text());
            assertEquals(wav.getSampleRate(), s.sampleRate());
            String snap = s.snapshot();
            try (MorseStream again = MorseStream.resume(wav.getSampleRate(), null, snap)) {
                again.push(x);
                again.flush();
                assertEquals(TEXT, again.text());
            }
        }
        assertEquals(TEXT, fin.toString());
        assertTrue(shown.isEmpty());
    }

    private static void apply(List<StreamEvent> events, StringBuilder fin, Map<Long, String> shown) {
        for (StreamEvent e : events) {
            switch (e.getKind()) {
                case PARTIAL -> {
                    StreamEvent.Partial p = (StreamEvent.Partial) e;
                    shown.put(p.getSeg(), p.getText());
                }
                case REVISE -> {
                    StreamEvent.Revise v = (StreamEvent.Revise) e;
                    if (v.getText().isEmpty()) shown.remove(v.getSeg()); else shown.put(v.getSeg(), v.getText());
                }
                case FINAL -> {
                    if (e instanceof StreamEvent.Final fe) {
                        shown.remove(fe.getSeg());
                        fin.append(fe.getText());
                    }
                }
                default -> { }
            }
        }
    }

    @Test
    void errorsAreCatchable() throws Exception {
        assertThrows(IllegalArgumentException.class, () -> new MorseStream(-1));
        assertThrows(IllegalArgumentException.class, () -> MorseRs.decodePcm(new float[10], -44100));
        MorseException e = assertThrows(MorseException.class, () -> MorseRs.decodePcm(new float[10], 8000, "{\"bogus\":1}"));
        assertEquals(ErrorKind.CONFIG, e.getKind());
        try {
            MorseRs.decodeWav("/nonexistent.wav");
            throw new AssertionError("no exception");
        } catch (MorseException io) {
            assertEquals(ErrorKind.IO, io.getKind());
        }
        float[] nan = new float[8000];
        java.util.Arrays.fill(nan, Float.NaN);
        assertEquals("no_signal", MorseRs.decodePcm(nan, 8000).getStatus());
        try (MorseStream s = new MorseStream(8000, null)) {
            s.push(nan);
            s.flush();
        }
    }

    @Test
    void packs() throws Exception {
        PackInfo p = MorseRs.loadPack(Files.readAllBytes(Fixtures.getRepo().resolve("packs/ru.mpk")));
        assertEquals("ru", p.getId());
        assertTrue(MorseRs.loadedPacks().stream().anyMatch(q -> q.getId().equals("ru")));
        assertEquals(Fixtures.RU_TEXT, MorseRs.decodePcm(Fixtures.renderRu(8000, 20), 8000, "{\"packs\":[\"ru\"]}").getText());
    }
}
