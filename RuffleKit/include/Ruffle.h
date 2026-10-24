/*
 * Ruffle.h - public C API of the Ruffle iOS framework.
 *
 * All functions must be called on the main thread. A player is created with
 * RufflePlayerCreate, driven by RufflePlayerTick + RufflePlayerRender, and
 * released with RufflePlayerDestroy.
 */

#ifndef RUFFLE_H
#define RUFFLE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Opaque player handle. */
typedef struct RufflePlayer *RufflePlayerRef;

/* Supersampling factor used by RuffleView (the C API takes it explicitly). */
#define RUFFLE_DEFAULT_SUPERSAMPLE 1.25

/*
 * Creates a player rendering `swf_data` into `gl_view`.
 *
 * gl_view       UIView whose layer is a CAEAGLLayer (may be any UIView).
 * width_px      viewport width in physical pixels (points * scale * supersample).
 * height_px     viewport height in physical pixels.
 * pixel_scale   view points -> viewport pixels factor (scale * supersample).
 * supersample   supersampling factor used for the offscreen texture (>= 1.0).
 *
 * Returns NULL on failure.
 */
RufflePlayerRef RufflePlayerCreate(const uint8_t *swf_data,
                                   size_t swf_len,
                                   void *gl_view,
                                   uint32_t width_px,
                                   uint32_t height_px,
                                   double pixel_scale,
                                   double supersample);

/* Releases a player. NULL is a no-op. */
void RufflePlayerDestroy(RufflePlayerRef player);

/* Advances the player by dt_seconds (clamped to [0, 1]). */
void RufflePlayerTick(RufflePlayerRef player, double dt_seconds);

/* Returns true when a new frame should be rendered. */
bool RufflePlayerNeedsRender(RufflePlayerRef player);

/* Renders one frame. */
void RufflePlayerRender(RufflePlayerRef player);

/*
 * Reattaches the GL drawable after returning from the background and forces
 * one redraw. Call after RuffleAudioResume when the app becomes active again.
 */
void RufflePlayerResumeSurface(RufflePlayerRef player);

/* Mouse/touch input, in view points (scaled internally by pixel_scale). */
void RuffleMouseMove(RufflePlayerRef player, float x, float y);
void RuffleMouseDown(RufflePlayerRef player, float x, float y);
void RuffleMouseUp(RufflePlayerRef player, float x, float y);

/* Pauses audio and releases the audio session (call before backgrounding). */
void RuffleAudioSuspend(void);

/* Reactivates the audio session (call after returning to the foreground). */
void RuffleAudioResume(void);

/* Sets the log file path. Pass NULL to disable logging. */
void RuffleSetLogPath(const char *path);

/* Appends one line to the configured log file. */
void RuffleLogMessage(const char *message);

/* Returns the framework version, e.g. "1.0.0". */
const char *RuffleGetVersion(void);

#ifdef __cplusplus
}
#endif

#endif /* RUFFLE_H */
