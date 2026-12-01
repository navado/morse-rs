/* Example: decode a WAV file in batch, then stream its samples.
 *
 *   cc -I bindings/c/include bindings/c/examples/decode.c -L target/release -lmorse -o decode
 *   ./decode clip.wav '{"beam":16}'
 *
 * Streaming needs PCM; this example reads a raw float32 file for that part
 * when given one (`./decode clip.wav '{}' clip.f32 8000`).
 */
#include <stdio.h>
#include <stdlib.h>
#include "morse.h"

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s file.wav [config.json] [samples.f32 sample_rate]\n", argv[0]);
        return 2;
    }
    const char *cfg = argc > 2 ? argv[2] : NULL;
    printf("morse %s\n", morse_version());

    char *res = morse_decode_file(argv[1], cfg);
    if (!res) {
        fprintf(stderr, "error: %s\n", morse_last_error());
        return 1;
    }
    printf("batch: %s\n", res);
    morse_string_free(res);

    if (argc > 4) {
        FILE *f = fopen(argv[3], "rb");
        if (!f) { perror(argv[3]); return 1; }
        MorseStream *s = morse_stream_new((uint32_t)atoi(argv[4]), cfg);
        if (!s) { fprintf(stderr, "error: %s\n", morse_last_error()); return 1; }
        float buf[160]; /* 20 ms at 8 kHz */
        size_t n;
        while ((n = fread(buf, sizeof(float), 160, f)) > 0) {
            morse_stream_push(s, buf, n);
            char *ev = morse_stream_poll(s);
            if (ev && ev[1] != ']') printf("events: %s\n", ev);
            morse_string_free(ev);
        }
        fclose(f);
        char *ev = morse_stream_flush(s);
        printf("flush: %s\n", ev);
        morse_string_free(ev);
        char *text = morse_stream_text(s);
        printf("stream text: %s\n", text);
        morse_string_free(text);
        morse_stream_free(s);
    }
    return 0;
}
