// C interface of the iPhone app's decoder (astrolabel-ios/src/lib.rs).
// The state (painted chart, payload) is global: one process, one chart.
// Every function may be called from any thread; none keeps a pointer after
// it returns, except the results freed with astrolabel_free_*.
#ifndef ASTROLABEL_H
#define ASTROLABEL_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Status of astrolabel_decode.
#define ASTROLABEL_OK 0
#define ASTROLABEL_LOW_CONFIDENCE 1
#define ASTROLABEL_NO_LATTICE 2
#define ASTROLABEL_TOO_FEW_CELLS 3
#define ASTROLABEL_BAD_INPUT 4

// Doubles astrolabel_decode writes: x, y (chart cells at the crop's center),
// angle (radians), cell pitch (frame px), confidence, cells used; 6..15 the
// homography chart cells -> frame px (row-major); 15..20 the pose (distance
// mm, height mm, tilt, tilt direction, roll in degrees; NaN if none);
// 20: 1 if tracked, 0 if searched.
#define ASTROLABEL_OUT_LEN 21
// Doubles astrolabel_paint writes: the region's blocks, the correction (cells) x, y,
// and the extent written (minX, minY, maxX, maxY).
#define ASTROLABEL_PAINT_LEN 7
// Doubles astrolabel_state writes: generation, minX, minY, maxX, maxY (NaN: empty).
#define ASTROLABEL_STATE_LEN 5
// Map pixels per chart cell, and per tile side.
#define ASTROLABEL_PPC 6
#define ASTROLABEL_TILE 240

// A camera frame in full-range 4:2:0 with interleaved chroma (NV12): what
// kCVPixelFormatType_420YpCbCr8BiPlanarFullRange delivers.
typedef struct {
    const uint8_t *y;
    size_t y_len;
    size_t y_row;
    const uint8_t *cbcr;
    size_t cbcr_len;
    size_t cbcr_row;
    size_t width;
    size_t height;
} AstrolabelFrame;

// Decodes the crop x crop pixels around (cx, cy) (the frame's center if
// cx < 0), shrunk to at most out_side. prior: 9 doubles or NULL. f_px: focal
// length in frame px, or 0 for no pose. out: ASTROLABEL_OUT_LEN doubles,
// written for OK and LOW_CONFIDENCE.
int32_t astrolabel_decode(const AstrolabelFrame *frame, size_t crop, double cx, double cy,
                          size_t out_side, double blue_weight, double f_px, double pitch_mm,
                          const double *prior, int64_t radius, double *out);

// Paints the frame onto the chart through hom (9 doubles), within r_max cells
// of (fx, fy). out: ASTROLABEL_PAINT_LEN doubles. Returns map px written, or -1.
int64_t astrolabel_paint(const AstrolabelFrame *frame, const double *hom, double fx, double fy,
                         double r_max, double *out);

// Clears the chart and the payload; undo brings them back (false: nothing to).
void astrolabel_clear(void);
bool astrolabel_undo_clear(void);

// The tiles as (tx, ty, version) triples; *count is the int32s returned.
// NULL while a paint holds the chart (keep the last state). An empty chart
// is not NULL. Free with astrolabel_free_ints.
int32_t *astrolabel_state(double *info, size_t *count);
void astrolabel_free_ints(int32_t *p, size_t count);

// Copies tile (tx, ty) as TILE*TILE 0xAARRGGBB pixels (not premultiplied);
// returns its version, or -1 if there is none or a paint holds the chart.
int32_t astrolabel_tile(int32_t tx, int32_t ty, uint32_t *out);

// The payload read, or NULL: a kind byte ('U' https link, 'T' text, 'B' bytes)
// and then the body. May take up to about a second. Free with astrolabel_free_bytes.
uint8_t *astrolabel_payload(size_t *len);
void astrolabel_free_bytes(uint8_t *p, size_t len);

// Measures a luma image: cell pitch px, RMS px, angle, then x, y, dx, dy per
// cell (px; the deviation's length in cells). NULL without a fix. Free with
// astrolabel_free_doubles.
double *astrolabel_measure(const uint8_t *luma, size_t len, size_t width, size_t height, size_t row,
                           size_t *count);
void astrolabel_free_doubles(double *p, size_t count);

// Diagnostics: appends every accepted fix's cell reads to a file; NULL stops.
void astrolabel_record_cells(const char *path);

#endif
