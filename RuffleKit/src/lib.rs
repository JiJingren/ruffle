//! Ruffle iOS static framework.
//!
//! The public surface is a plain C API (prefix `Ruffle`, declared in
//! `include/Ruffle.h`) plus an Objective-C convenience wrapper (`RuffleView`).
//!
//! The player is single-threaded: every call must be made on the main thread
//! (UIKit and the EAGL context are main-thread bound).

mod audio;
mod gles;
mod log;

use std::any::Any;
use std::ffi::{c_char, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};
use std::slice;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use ruffle_core::backend::log::LogBackend;
use ruffle_core::config::Letterbox;
use ruffle_core::events::{MouseButton, PlayerEvent};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::SwfMovie;
use ruffle_core::{FloatDuration, Player, PlayerBuilder, StageAlign, StageScaleMode};

/// Opaque player handle handed out to C/ObjC callers.
pub struct RufflePlayer {
    player: Arc<Mutex<Player>>,
    /// View points -> viewport pixels factor (contentScaleFactor * supersample).
    pixel_scale: f32,
}

struct RuffleLog;

impl LogBackend for RuffleLog {
    fn avm_trace(&self, message: &str) {
        log::log_line(message);
    }

    fn avm_warning(&self, message: &str) {
        log::log_line(&format!("warning: {message}"));
    }
}

#[derive(Clone, Copy)]
enum MousePhase {
    Move,
    Down,
    Up,
}

fn mouse(player: *mut RufflePlayer, x: f32, y: f32, phase: MousePhase) {
    if player.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let p = unsafe { &mut *player };
        let (x, y) = ((x * p.pixel_scale) as f64, (y * p.pixel_scale) as f64);
        let Ok(mut pl) = p.player.lock() else {
            return;
        };
        match phase {
            MousePhase::Move => {
                pl.handle_event(PlayerEvent::MouseMove { x, y });
            }
            MousePhase::Down => {
                pl.handle_event(PlayerEvent::MouseMove { x, y });
                pl.handle_event(PlayerEvent::MouseDown {
                    x,
                    y,
                    button: MouseButton::Left,
                    index: None,
                });
            }
            MousePhase::Up => {
                pl.handle_event(PlayerEvent::MouseMove { x, y });
                pl.handle_event(PlayerEvent::MouseUp {
                    x,
                    y,
                    button: MouseButton::Left,
                });
            }
        }
    }));
}

/// Creates a player rendering `swf_data` into `gl_view`.
///
/// `width_px`/`height_px` are the viewport dimensions in physical pixels
/// (already multiplied by `supersample`). `pixel_scale` converts view points
/// to viewport pixels for mouse input. Returns NULL on failure.
#[no_mangle]
pub extern "C" fn RufflePlayerCreate(
    swf_data: *const u8,
    swf_len: usize,
    gl_view: *mut c_void,
    width_px: u32,
    height_px: u32,
    pixel_scale: f64,
    supersample: f64,
) -> *mut RufflePlayer {
    if swf_data.is_null() || swf_len == 0 || gl_view.is_null() {
        return ptr::null_mut();
    }
    let pixel_scale = if pixel_scale.is_finite() && pixel_scale > 0.0 {
        pixel_scale
    } else {
        1.0
    };
    let supersample = if supersample.is_finite() && supersample >= 1.0 {
        supersample
    } else {
        1.0
    };
    catch_unwind(AssertUnwindSafe(|| unsafe {
        create_inner(
            swf_data,
            swf_len,
            gl_view,
            width_px,
            height_px,
            pixel_scale,
            supersample,
        )
    }))
    .unwrap_or(ptr::null_mut())
}

unsafe fn create_inner(
    swf_data: *const u8,
    swf_len: usize,
    gl_view: *mut c_void,
    width_px: u32,
    height_px: u32,
    pixel_scale: f64,
    supersample: f64,
) -> *mut RufflePlayer {
    let bytes = slice::from_raw_parts(swf_data, swf_len);
    let movie = match SwfMovie::from_data(bytes, "file:///game.swf".into(), None, None) {
        Ok(movie) => movie,
        Err(e) => {
            log::log_line(&format!("## swf_parse_fail: {e}"));
            return ptr::null_mut();
        }
    };

    let view = match Retained::retain(gl_view as *mut AnyObject) {
        Some(view) => view,
        None => return ptr::null_mut(),
    };

    let renderer = match gles::IosGlesRenderer::new(view, supersample as f32) {
        Ok(renderer) => renderer,
        Err(e) => {
            log::log_line(&format!("## gl_init_fail: {e}"));
            return ptr::null_mut();
        }
    };

    let mut builder = PlayerBuilder::new()
        .with_movie(movie)
        .with_log(RuffleLog)
        .with_autoplay(true)
        // Content keeps its aspect ratio with black margins; the view itself
        // always fills the device screen natively.
        .with_scale_mode(StageScaleMode::ShowAll, true)
        .with_align(StageAlign::default(), true)
        .with_letterbox(Letterbox::On)
        .with_viewport_dimensions(width_px.max(1), height_px.max(1), pixel_scale)
        .with_renderer(renderer);

    match audio::IosAudioBackend::new() {
        Ok(audio) => {
            builder = builder.with_audio(audio);
        }
        Err(e) => {
            log::log_line(&format!("## audio_fail: {e}"));
        }
    }

    let player = builder.build();
    {
        let mut pl = player.lock().unwrap();
        pl.preload(&mut ExecutionLimit::none());
        if pl.needs_render() {
            pl.render();
        }
    }

    Box::into_raw(Box::new(RufflePlayer {
        player,
        pixel_scale: pixel_scale as f32,
    }))
}

/// Destroys a player created by `RufflePlayerCreate`. NULL is a no-op.
#[no_mangle]
pub extern "C" fn RufflePlayerDestroy(player: *mut RufflePlayer) {
    if player.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        // Drop the player (and its GL objects) first, then clear the current
        // EAGL context so nothing can touch the dead drawable afterwards.
        drop(Box::from_raw(player));
        let _: () = msg_send![class!(EAGLContext), setCurrentContext: ptr::null::<AnyObject>()];
    }));
}

/// Advances the player by `dt_seconds` (clamped to [0, 1] seconds).
#[no_mangle]
pub extern "C" fn RufflePlayerTick(player: *mut RufflePlayer, dt_seconds: f64) {
    if player.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let p = unsafe { &mut *player };
        let dt = if dt_seconds.is_finite() && dt_seconds > 0.0 {
            Duration::from_secs_f64(dt_seconds.min(1.0))
        } else {
            Duration::from_millis(16)
        };
        let Ok(mut pl) = p.player.lock() else {
            return;
        };
        pl.tick(FloatDuration::from_std(dt));
    }));
}

/// Returns true when a frame should be rendered.
#[no_mangle]
pub extern "C" fn RufflePlayerNeedsRender(player: *mut RufflePlayer) -> bool {
    if player.is_null() {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let p = &*player;
        let Ok(mut pl) = p.player.lock() else {
            return false;
        };
        pl.needs_render()
    }))
    .unwrap_or(false)
}

/// Renders one frame. Callers usually guard this with
/// `RufflePlayerNeedsRender`, but calling it directly forces a redraw.
#[no_mangle]
pub extern "C" fn RufflePlayerRender(player: *mut RufflePlayer) {
    if player.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        let p = &mut *player;
        let Ok(mut pl) = p.player.lock() else {
            return;
        };
        pl.render();
    }));
}

/// Reattaches the GL drawable after the app returns from the background and
/// forces one redraw. Safe to call while already foregrounded.
#[no_mangle]
pub extern "C" fn RufflePlayerResumeSurface(player: *mut RufflePlayer) {
    if player.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        let p = &mut *player;
        let Ok(mut pl) = p.player.lock() else {
            return;
        };
        let backend: &mut dyn ruffle_render::backend::RenderBackend = pl.renderer_mut();
        let backend: &mut dyn Any = backend;
        if let Some(renderer) = backend.downcast_mut::<gles::IosGlesRenderer>() {
            renderer.resume_surface();
        }
        pl.render();
    }));
}

#[no_mangle]
pub extern "C" fn RuffleMouseMove(player: *mut RufflePlayer, x: f32, y: f32) {
    mouse(player, x, y, MousePhase::Move);
}

#[no_mangle]
pub extern "C" fn RuffleMouseDown(player: *mut RufflePlayer, x: f32, y: f32) {
    mouse(player, x, y, MousePhase::Down);
}

#[no_mangle]
pub extern "C" fn RuffleMouseUp(player: *mut RufflePlayer, x: f32, y: f32) {
    mouse(player, x, y, MousePhase::Up);
}

/// Pauses audio and releases the audio session (call before backgrounding).
#[no_mangle]
pub extern "C" fn RuffleAudioSuspend() {
    let _ = catch_unwind(AssertUnwindSafe(audio::suspend));
}

/// Reactivates the audio session (call after returning to the foreground).
#[no_mangle]
pub extern "C" fn RuffleAudioResume() {
    let _ = catch_unwind(AssertUnwindSafe(audio::resume));
}

/// Sets the log file path (NULL disables logging).
#[no_mangle]
pub extern "C" fn RuffleSetLogPath(path: *const c_char) {
    let path = if path.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(path) }
            .to_str()
            .ok()
            .map(PathBuf::from)
    };
    log::set_log_path(path);
}

/// Appends one line to the log configured by `RuffleSetLogPath`.
#[no_mangle]
pub extern "C" fn RuffleLogMessage(message: *const c_char) {
    if message.is_null() {
        return;
    }
    if let Ok(text) = unsafe { CStr::from_ptr(message) }.to_str() {
        log::log_line(text);
    }
}

/// Returns the framework version as a static NUL-terminated string.
#[no_mangle]
pub extern "C" fn RuffleGetVersion() -> *const c_char {
    c"1.0.0".as_ptr()
}
