/* Streaming latency probe for the C ABI.
 *
 *   latency <samples.f32> <sample_rate>
 *
 * Pushes the file in 10 ms chunks through morse_stream_*, polling events
 * after each chunk as a live host would, and prints one line per chunk in
 * which the shown text changed: "<stream time s>\t<text>". The Rust test
 * (tests/c_abi.rs) turns these into per-letter latencies.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "morse.h"

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s samples.f32 sample_rate\n", argv[0]);
        return 2;
    }
    FILE *f = fopen(argv[1], "rb");
    if (!f) { perror(argv[1]); return 1; }
    unsigned sr = (unsigned)atoi(argv[2]);
    MorseStream *s = morse_stream_new(sr, "{}");
    if (!s) { fprintf(stderr, "error: %s\n", morse_last_error()); return 1; }
    size_t chunk = sr / 100, total = 0, n;
    float *buf = malloc(chunk * sizeof(float));
    char last[4096] = "";
    while ((n = fread(buf, sizeof(float), chunk, f)) > 0) {
        if (morse_stream_push(s, buf, n) != 0) { fprintf(stderr, "push: %s\n", morse_last_error()); return 1; }
        total += n;
        char *ev = morse_stream_poll(s);
        if (!ev) { fprintf(stderr, "poll: %s\n", morse_last_error()); return 1; }
        morse_string_free(ev);
        char *text = morse_stream_text(s);
        if (strcmp(text, last) != 0) {
            printf("%.4f\t%s\n", (double)total / sr, text);
            strncpy(last, text, sizeof last - 1);
        }
        morse_string_free(text);
    }
    char *ev = morse_stream_flush(s);
    morse_string_free(ev);
    morse_stream_free(s);
    free(buf);
    fclose(f);
    return 0;
}
