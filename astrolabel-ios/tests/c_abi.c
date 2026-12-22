// The bridge as C sees it: the header compiles, the struct matches, and a
// frame goes through every function. Built and run by tests/c_abi.rs, which
// passes a raw NV12 file, its width, height and bytes a row.
#include "../include/astrolabel.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(c) do { if (!(c)) { fprintf(stderr, "line %d: %s\n", __LINE__, #c); return 1; } } while (0)

int main(int argc, char **argv) {
    CHECK(argc == 5);
    size_t w = strtoul(argv[2], 0, 10), h = strtoul(argv[3], 0, 10), row = strtoul(argv[4], 0, 10);
    size_t yl = row * h, cl = row * h / 2;
    uint8_t *buf = malloc(yl + cl);
    FILE *f = fopen(argv[1], "rb");
    CHECK(f && fread(buf, 1, yl + cl, f) == yl + cl);
    fclose(f);
    AstrolabelFrame fr = {buf, yl, row, buf + yl, cl, row, w, h};
    double out[ASTROLABEL_OUT_LEN], again[ASTROLABEL_OUT_LEN], po[ASTROLABEL_PAINT_LEN], info[ASTROLABEL_STATE_LEN];
    size_t n = 99;

    // Nothing yet: an empty chart is a list of none, not NULL.
    int32_t *t = astrolabel_state(info, &n);
    CHECK(t && n == 0 && isnan(info[1]));
    astrolabel_free_ints(t, n);
    CHECK(!astrolabel_undo_clear());

    CHECK(astrolabel_decode(&fr, 320, -1, -1, 280, 1.0, 1400, 1, NULL, 12, out) == ASTROLABEL_OK);
    CHECK(out[20] == 0 && out[4] >= 1.5 && !isnan(out[17]));
    CHECK(astrolabel_decode(&fr, 320, -1, -1, 280, 1.0, 0, 0, out + 6, 12, again) == ASTROLABEL_OK);
    CHECK(again[20] == 1 && fabs(again[0] - out[0]) < 0.1 && fabs(again[1] - out[1]) < 0.1 && isnan(again[17]));

    CHECK(astrolabel_paint(&fr, out + 6, out[0], out[1], 100, po) > 0);
    CHECK(po[0] > 0 && po[3] < po[5]);
    t = astrolabel_state(info, &n);
    CHECK(t && n > 0 && n % 3 == 0 && info[1] < info[3]);
    uint32_t *px = malloc(4 * ASTROLABEL_TILE * ASTROLABEL_TILE);
    CHECK(astrolabel_tile(t[0], t[1], px) == t[2]);
    CHECK(astrolabel_tile(9999, 9999, px) == -1);
    free(px);
    astrolabel_free_ints(t, n);

    uint8_t *p = astrolabel_payload(&n);
    CHECK(p && n == 1 + strlen("https://example.com/a") && !memcmp(p, "Uhttps://example.com/a", n));
    astrolabel_free_bytes(p, n);

    astrolabel_clear();
    t = astrolabel_state(info, &n);
    CHECK(t && n == 0);
    astrolabel_free_ints(t, n);
    CHECK(!astrolabel_payload(&n));
    CHECK(astrolabel_undo_clear());
    p = astrolabel_payload(&n);
    CHECK(p);
    astrolabel_free_bytes(p, n);

    double *m = astrolabel_measure(buf, yl, w, h, row, &n);
    CHECK(m && (n - 3) % 4 == 0 && n > 3 + 4 * 1000 && fabs(m[0] - out[3]) < 0.5);
    astrolabel_free_doubles(m, n);

    // Bad input is refused, not read.
    CHECK(astrolabel_decode(NULL, 320, -1, -1, 280, 1, 0, 0, NULL, 12, out) == ASTROLABEL_BAD_INPUT);
    AstrolabelFrame bad = fr;
    bad.cbcr_len = 10;
    CHECK(astrolabel_decode(&bad, 320, -1, -1, 280, 1, 0, 0, NULL, 12, out) == ASTROLABEL_BAD_INPUT);
    CHECK(astrolabel_paint(&bad, out + 6, 0, 0, 100, NULL) == -1);
    CHECK(!astrolabel_measure(buf, 10, w, h, row, &n));
    CHECK(!astrolabel_payload(NULL));
    astrolabel_record_cells(NULL);
    free(buf);
    puts("ok");
    return 0;
}
