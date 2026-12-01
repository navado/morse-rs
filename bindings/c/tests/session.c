/* Session state through the C ABI: decode a clip, snapshot, resume a new
 * decoder from the snapshot and decode the clip again; also manual priors.
 *
 *   ./session clip.f32 8000
 *
 * Prints the snapshot, then one line per run: "<name>\t<final text>".
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "morse.h"

static float *load(const char *path, size_t *n) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long bytes = ftell(f);
    fseek(f, 0, SEEK_SET);
    float *x = malloc((size_t)bytes);
    *n = fread(x, sizeof(float), (size_t)bytes / sizeof(float), f);
    fclose(f);
    return x;
}

static int run(const char *name, MorseStream *s, const float *x, size_t n) {
    if (!s) { fprintf(stderr, "%s: %s\n", name, morse_last_error()); return 1; }
    for (size_t i = 0; i < n; i += 160) {
        morse_stream_push(s, x + i, n - i < 160 ? n - i : 160);
        morse_string_free(morse_stream_poll(s));
    }
    morse_string_free(morse_stream_flush(s));
    char *t = morse_stream_text(s);
    printf("%s\t%s\n", name, t);
    morse_string_free(t);
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: %s samples.f32 sample_rate\n", argv[0]); return 2; }
    size_t n = 0;
    float *x = load(argv[1], &n);
    if (!x) { perror(argv[1]); return 1; }
    uint32_t sr = (uint32_t)atoi(argv[2]);

    MorseStream *s = morse_stream_new(sr, NULL);
    if (run("cold", s, x, n)) return 1;
    char *snap = morse_stream_snapshot(s, 1);
    if (!snap) { fprintf(stderr, "snapshot: %s\n", morse_last_error()); return 1; }
    printf("snapshot\t%s\n", snap);
    morse_stream_free(s);

    MorseStream *r = morse_stream_resume(sr, NULL, snap, 0.0);
    if (run("resumed", r, x, n)) return 1;
    morse_stream_free(r);

    char *pj = morse_priors_from_snapshot(snap, 0.0, 0.0);
    char *res = morse_decode_pcm_with_priors(x, n, sr, NULL, pj);
    if (!res) { fprintf(stderr, "batch: %s\n", morse_last_error()); return 1; }
    printf("batch\t%s\n", res);
    morse_string_free(res);
    morse_string_free(pj);
    morse_string_free(snap);

    MorseStream *m = morse_stream_new_with_priors(sr, NULL, "{\"wpm\":20,\"carrier_hz\":700}");
    if (run("manual", m, x, n)) return 1;
    morse_stream_free(m);

    if (morse_stream_resume(sr, NULL, "{\"version\":99,\"header\":{}}", 0.0) != NULL) return 1;
    printf("error\t%s\n", morse_last_error());
    free(x);
    return 0;
}
