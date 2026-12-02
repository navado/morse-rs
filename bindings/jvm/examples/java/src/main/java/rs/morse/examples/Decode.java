// Decode a WAV file in batch, then stream its samples in 20 ms chunks and
// print the events as they come.
//
//   ./gradlew :examples:java:run --args="clip.wav '{\"beam\":16}'"
package rs.morse.examples;

import java.util.List;
import java.util.Locale;
import rs.morse.DecodeResult;
import rs.morse.MorseException;
import rs.morse.MorseRs;
import rs.morse.MorseStream;
import rs.morse.StreamEvent;
import rs.morse.Wav;

public final class Decode {
    public static void main(String[] args) {
        if (args.length < 1) {
            System.err.println("usage: decode file.wav [config.json]");
            System.exit(2);
        }
        String path = args[0];
        String config = args.length > 1 ? args[1] : null;
        System.out.println("morse " + MorseRs.version());
        try {
            DecodeResult r = MorseRs.decodeFile(path, config);
            System.out.printf("batch: %s (wpm %s, carrier %s Hz, status %s)%n", r.getText(), r.getWpm(), r.getCarrierHz(), r.getStatus());

            Wav wav = MorseRs.readWav(path);
            float[] x = wav.getSamples();
            int sr = wav.getSampleRate();
            int chunk = sr / 50; // 20 ms
            try (MorseStream s = new MorseStream(sr, config)) {
                for (int i = 0; i < x.length; i += chunk) {
                    int n = Math.min(chunk, x.length - i);
                    show((double) (i + n) / sr, s.push(x, i, n));
                }
                show(wav.getDurationS(), s.flush());
                System.out.println("stream text: " + s.text());
            }
        } catch (MorseException e) {
            System.err.println("error (" + e.getKind() + "): " + e.getMessage());
            System.exit(1);
        }
    }

    private static void show(double t, List<StreamEvent> events) {
        String at = String.format(Locale.ROOT, "%6.2f s", t);
        for (StreamEvent e : events) {
            if (e instanceof StreamEvent.Partial p) {
                System.out.println(at + " partial #" + p.getSeg() + " '" + p.getText() + "' " + p.getRaw());
            } else if (e instanceof StreamEvent.Revise v) {
                System.out.println(at + " revise  #" + v.getSeg() + " '" + v.getText() + "' " + v.getRaw());
            } else if (e instanceof StreamEvent.Final f) {
                System.out.println(at + " final   #" + f.getSeg() + " '" + f.getText() + "'");
            } else if (e instanceof StreamEvent.Meta m) {
                System.out.println(at + " meta     " + m.getStatus() + " wpm " + m.getWpm() + " carrier " + m.getCarrierHz() + " Hz snr " + m.getSnrDb() + " dB");
            } else if (e instanceof StreamEvent.Code c) {
                System.out.println(at + " code     " + c.getToken().getText() + ": " + c.getToken().getMeaning() + " (" + c.getToken().getPack() + ")");
            } else if (e instanceof StreamEvent.Other o) {
                System.out.println(at + " other    " + o.getJson());
            }
        }
    }
}
