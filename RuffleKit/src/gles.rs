//! OpenGL ES 2.0 (EAGL) render backend for iOS (armv7 / iPhone 4S).
//!
//! Mirrors the wgpu backend's semantics: tessellated meshes, premultiplied
//! alpha output everywhere, 256px gradient LUTs, stencil-based masks.
#![allow(dead_code)]

use std::any::Any;
use std::borrow::Cow;
use std::ffi::{c_void, CString};
use std::os::raw::c_char;
use std::sync::Arc;

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use ruffle_render::backend::{
    BitmapCacheEntry, Context3DProfile, PixelBenderOutput, PixelBenderTarget, RenderBackend,
    ShapeHandle, ShapeHandleImpl, ViewportDimensions,
};
use ruffle_render::bitmap::{
    Bitmap, BitmapHandle, BitmapHandleImpl, BitmapSource, PixelRegion, PixelSnapping, RgbaBufRead,
    SyncHandle,
};
use ruffle_render::commands::{CommandHandler, CommandList, RenderBlendMode};
use ruffle_render::error::Error;
use ruffle_render::lines::{emulate_line, emulate_line_rect};
use ruffle_render::matrix::Matrix;
use ruffle_render::pixel_bender::{PixelBenderShader, PixelBenderShaderHandle};
use ruffle_render::pixel_bender_support::PixelBenderShaderArgument;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::{DistilledShape, GradientType};
use ruffle_render::tessellator::{self, ShapeTessellator};
use ruffle_render::transform::Transform;
use swf::{BlendMode, Color, ColorTransform, GradientInterpolation, GradientSpread};

#[link(name = "OpenGLES", kind = "framework")]
extern "C" {
    fn glGetString(name: u32) -> *const u8;
    fn glGetError() -> u32;
    fn glGetIntegerv(name: u32, out: *mut i32);

    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(mask: u32);
    fn glClearStencil(s: u32);
    fn glPixelStorei(pname: u32, param: i32);

    fn glEnable(cap: u32);
    fn glDisable(cap: u32);
    fn glColorMask(r: u8, g: u8, b: u8, a: u8);

    fn glBlendFunc(sfactor: u32, dfactor: u32);
    fn glBlendFuncSeparate(src_rgb: u32, dst_rgb: u32, src_a: u32, dst_a: u32);
    fn glBlendEquation(mode: u32);
    fn glBlendEquationSeparate(mode_rgb: u32, mode_alpha: u32);

    fn glStencilFunc(func: u32, ref_value: i32, mask: u32);
    fn glStencilOp(fail: u32, zfail: u32, zpass: u32);
    fn glStencilMask(mask: u32);

    fn glDrawElements(mode: u32, count: i32, ty: u32, indices: *const c_void);

    fn glGenBuffers(n: i32, buffers: *mut u32);
    fn glBindBuffer(target: u32, buffer: u32);
    fn glBufferData(target: u32, size: isize, data: *const c_void, usage: u32);
    fn glDeleteBuffers(n: i32, buffers: *const u32);

    fn glGenTextures(n: i32, textures: *mut u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glActiveTexture(texture: u32);
    fn glTexImage2D(
        target: u32,
        level: i32,
        internalformat: i32,
        width: i32,
        height: i32,
        border: i32,
        format: u32,
        ty: u32,
        pixels: *const c_void,
    );
    fn glTexSubImage2D(
        target: u32,
        level: i32,
        xoffset: i32,
        yoffset: i32,
        width: i32,
        height: i32,
        format: u32,
        ty: u32,
        pixels: *const c_void,
    );
    fn glTexParameteri(target: u32, pname: u32, param: i32);
    fn glDeleteTextures(n: i32, textures: *const u32);

    fn glGenFramebuffers(n: i32, framebuffers: *mut u32);
    fn glBindFramebuffer(target: u32, framebuffer: u32);
    fn glFramebufferTexture2D(
        target: u32,
        attachment: u32,
        textarget: u32,
        texture: u32,
        level: i32,
    );
    fn glFramebufferRenderbuffer(
        target: u32,
        attachment: u32,
        renderbuffertarget: u32,
        renderbuffer: u32,
    );
    fn glCheckFramebufferStatus(target: u32) -> u32;
    fn glDeleteFramebuffers(n: i32, framebuffers: *const u32);

    fn glGenRenderbuffers(n: i32, renderbuffers: *mut u32);
    fn glBindRenderbuffer(target: u32, renderbuffer: u32);
    fn glRenderbufferStorage(target: u32, format: u32, width: i32, height: i32);
    fn glGetRenderbufferParameteriv(target: u32, pname: u32, params: *mut i32);
    fn glDeleteRenderbuffers(n: i32, renderbuffers: *const u32);

    fn glCreateShader(ty: u32) -> u32;
    fn glShaderSource(shader: u32, count: i32, string: *const *const c_char, length: *const i32);
    fn glCompileShader(shader: u32);
    fn glGetShaderiv(shader: u32, pname: u32, params: *mut i32);
    fn glGetShaderInfoLog(shader: u32, buf_size: i32, length: *mut i32, info_log: *mut c_char);
    fn glDeleteShader(shader: u32);

    fn glCreateProgram() -> u32;
    fn glAttachShader(program: u32, shader: u32);
    fn glBindAttribLocation(program: u32, index: u32, name: *const c_char);
    fn glLinkProgram(program: u32);
    fn glGetProgramiv(program: u32, pname: u32, params: *mut i32);
    fn glGetProgramInfoLog(program: u32, buf_size: i32, length: *mut i32, info_log: *mut c_char);
    fn glUseProgram(program: u32);
    fn glGetUniformLocation(program: u32, name: *const c_char) -> i32;
    fn glDeleteProgram(program: u32);

    fn glUniform1i(loc: i32, v0: i32);
    fn glUniform1f(loc: i32, v0: f32);
    fn glUniform4fv(loc: i32, count: i32, value: *const f32);
    fn glUniformMatrix3fv(loc: i32, count: i32, transpose: u8, value: *const f32);

    fn glVertexAttribPointer(
        index: u32,
        size: i32,
        ty: u32,
        normalized: u8,
        stride: i32,
        pointer: *const c_void,
    );
    fn glEnableVertexAttribArray(index: u32);
    fn glDisableVertexAttribArray(index: u32);

    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, pixels: *mut c_void);
    fn glFinish();
}

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {}

pub const GL_VENDOR: u32 = 0x1F00;
pub const GL_RENDERER: u32 = 0x1F01;
pub const GL_VERSION: u32 = 0x1F02;
pub const GL_EXTENSIONS: u32 = 0x1F03;
pub const GL_NO_ERROR: u32 = 0;
pub const GL_TRIANGLES: u32 = 0x0004;
pub const GL_UNSIGNED_BYTE: u32 = 0x1401;
pub const GL_UNSIGNED_SHORT: u32 = 0x1403;
pub const GL_UNSIGNED_INT: u32 = 0x1405;
pub const GL_FLOAT: u32 = 0x1406;
pub const GL_RGB: u32 = 0x1907;
pub const GL_RGBA: u32 = 0x1908;
pub const GL_NEVER: u32 = 0x0200;
pub const GL_LESS: u32 = 0x0201;
pub const GL_EQUAL: u32 = 0x0202;
pub const GL_ALWAYS: u32 = 0x0207;
pub const GL_SRC_COLOR: u32 = 0x0300;
pub const GL_ONE_MINUS_SRC_COLOR: u32 = 0x0301;
pub const GL_SRC_ALPHA: u32 = 0x0302;
pub const GL_ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
pub const GL_DST_ALPHA: u32 = 0x0304;
pub const GL_ONE_MINUS_DST_ALPHA: u32 = 0x0305;
pub const GL_DST_COLOR: u32 = 0x0306;
pub const GL_ONE_MINUS_DST_COLOR: u32 = 0x0307;
pub const GL_ZERO: u32 = 0;
pub const GL_ONE: u32 = 1;
pub const GL_CULL_FACE: u32 = 0x0B44;
pub const GL_DEPTH_TEST: u32 = 0x0B71;
pub const GL_STENCIL_TEST: u32 = 0x0B90;
pub const GL_BLEND: u32 = 0x0BE2;
pub const GL_SCISSOR_TEST: u32 = 0x0C11;
pub const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub const GL_TEXTURE_2D: u32 = 0x0DE1;
pub const GL_KEEP: u32 = 0x1E00;
pub const GL_REPLACE: u32 = 0x1E01;
pub const GL_INCR: u32 = 0x1E02;
pub const GL_DECR: u32 = 0x1E03;
pub const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
pub const GL_TEXTURE_WRAP_S: u32 = 0x2802;
pub const GL_TEXTURE_WRAP_T: u32 = 0x2803;
pub const GL_NEAREST: u32 = 0x2600;
pub const GL_LINEAR: u32 = 0x2601;
pub const GL_REPEAT: u32 = 0x2901;
pub const GL_CLAMP_TO_EDGE: u32 = 0x812F;
pub const GL_TEXTURE0: u32 = 0x84C0;
pub const GL_ARRAY_BUFFER: u32 = 0x8892;
pub const GL_ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
pub const GL_STATIC_DRAW: u32 = 0x88E4;
pub const GL_DYNAMIC_DRAW: u32 = 0x88E8;
pub const GL_FRAGMENT_SHADER: u32 = 0x8B30;
pub const GL_VERTEX_SHADER: u32 = 0x8B31;
pub const GL_COMPILE_STATUS: u32 = 0x8B81;
pub const GL_LINK_STATUS: u32 = 0x8B82;
pub const GL_INFO_LOG_LENGTH: u32 = 0x8B84;
pub const GL_FRAMEBUFFER: u32 = 0x8D40;
pub const GL_RENDERBUFFER: u32 = 0x8D41;
pub const GL_RENDERBUFFER_WIDTH: u32 = 0x8D42;
pub const GL_RENDERBUFFER_HEIGHT: u32 = 0x8D43;
pub const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub const GL_STENCIL_ATTACHMENT: u32 = 0x8D20;
pub const GL_STENCIL_INDEX8: u32 = 0x8D48;
pub const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub const GL_FUNC_ADD: u32 = 0x8006;
pub const GL_FUNC_SUBTRACT: u32 = 0x800A;
pub const GL_FUNC_REVERSE_SUBTRACT: u32 = 0x800B;
pub const GL_MIN: u32 = 0x8007;
pub const GL_MAX: u32 = 0x8008;
pub const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
pub const GL_STENCIL_BUFFER_BIT: u32 = 0x0400;

const GRADIENT_SIZE: usize = 256;

pub fn log_line(line: &str) {
    use std::io::Write;
    for p in crate::log::log_paths() {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

unsafe fn gl_err(where_: &str) {
    let e = glGetError();
    if e != GL_NO_ERROR {
        log_line(&format!("## gl_err {where_}: 0x{e:04x}"));
    }
}

unsafe fn compile_shader(kind: u32, src: &str) -> Result<u32, String> {
    let sh = glCreateShader(kind);
    let c = CString::new(src).map_err(|e| e.to_string())?;
    let ptr: *const c_char = c.as_ptr();
    glShaderSource(sh, 1, &ptr, std::ptr::null());
    glCompileShader(sh);
    let mut status = 0;
    glGetShaderiv(sh, GL_COMPILE_STATUS, &mut status);
    if status == 0 {
        let mut len = 0;
        glGetShaderiv(sh, GL_INFO_LOG_LENGTH, &mut len);
        let mut buf = vec![0u8; len.max(1) as usize];
        glGetShaderInfoLog(
            sh,
            buf.len() as i32,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_char,
        );
        return Err(String::from_utf8_lossy(&buf).trim().to_string());
    }
    Ok(sh)
}

unsafe fn link_program(vs: &str, fs: &str) -> Result<u32, String> {
    let v = compile_shader(GL_VERTEX_SHADER, vs)?;
    let f = compile_shader(GL_FRAGMENT_SHADER, fs)?;
    let p = glCreateProgram();
    glAttachShader(p, v);
    glAttachShader(p, f);
    glBindAttribLocation(p, 0, c"a_pos".as_ptr());
    glBindAttribLocation(p, 1, c"a_color".as_ptr());
    glBindAttribLocation(p, 1, c"a_uv".as_ptr());
    glLinkProgram(p);
    let mut status = 0;
    glGetProgramiv(p, GL_LINK_STATUS, &mut status);
    glDeleteShader(v);
    glDeleteShader(f);
    if status == 0 {
        let mut len = 0;
        glGetProgramiv(p, GL_INFO_LOG_LENGTH, &mut len);
        let mut buf = vec![0u8; len.max(1) as usize];
        glGetProgramInfoLog(
            p,
            buf.len() as i32,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_char,
        );
        return Err(String::from_utf8_lossy(&buf).trim().to_string());
    }
    Ok(p)
}

unsafe fn uniform(p: u32, name: &str) -> i32 {
    let c = CString::new(name).unwrap();
    glGetUniformLocation(p, c.as_ptr())
}

#[derive(Clone, Copy)]
struct ColorProg {
    prog: u32,
    u_mvp: i32,
    u_mult: i32,
    u_add: i32,
}

#[derive(Clone, Copy)]
struct BlitProg {
    prog: u32,
    u_tex: i32,
    u_ss: i32,
}

#[derive(Clone, Copy)]
struct UvProg {
    prog: u32,
    u_mvp: i32,
    u_mult: i32,
    u_add: i32,
    u_tex: i32,
    u_unmult: i32,
    u_shape: i32,
    u_focal: i32,
    u_repeat: i32,
    u_interp: i32,
}

struct Quad {
    color_vbo: u32,
    clip_vbo: u32,
    scratch_vbo: u32,
    ibo: u32,
}

unsafe fn make_quad() -> u32 {
    let mut id = 0u32;
    glGenBuffers(1, &mut id);
    glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, id);
    let idx: [u16; 6] = [0, 1, 2, 1, 3, 2];
    glBufferData(
        GL_ELEMENT_ARRAY_BUFFER,
        std::mem::size_of_val(&idx) as isize,
        idx.as_ptr() as *const c_void,
        GL_STATIC_DRAW,
    );
    id
}

unsafe fn make_vbo(data: &[f32]) -> u32 {
    let mut id = 0u32;
    glGenBuffers(1, &mut id);
    glBindBuffer(GL_ARRAY_BUFFER, id);
    glBufferData(
        GL_ARRAY_BUFFER,
        std::mem::size_of_val(data) as isize,
        data.as_ptr() as *const c_void,
        GL_STATIC_DRAW,
    );
    id
}

const BLIT_VS: &str = r#"attribute vec2 a_pos;
varying vec2 v_uv;
void main() {
    v_uv = a_pos;
    gl_Position = vec4(a_pos * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const BLIT_FS: &str = r#"#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 v_uv;
uniform sampler2D u_tex;
uniform vec4 u_ss;
void main() {
    gl_FragColor = texture2D(u_tex, mix(u_ss.xy, u_ss.zw, v_uv));
}
"#;

const COLOR_VS: &str = r#"attribute vec2 a_pos;
attribute vec4 a_color;
uniform mat3 u_mvp;
varying vec4 v_color;
void main() {
    v_color = a_color;
    gl_Position = vec4(u_mvp * vec3(a_pos, 1.0), 1.0);
}
"#;

const COLOR_FS: &str = r#"#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec4 v_color;
uniform vec4 u_mult;
uniform vec4 u_add;
void main() {
    vec4 c = clamp(v_color * u_mult + u_add, 0.0, 1.0);
    gl_FragColor = vec4(c.rgb * c.a, c.a);
}
"#;

const UV_VS: &str = r#"attribute vec2 a_pos;
attribute vec2 a_uv;
uniform mat3 u_mvp;
varying vec2 v_uv;
void main() {
    v_uv = a_uv;
    gl_Position = vec4(u_mvp * vec3(a_pos, 1.0), 1.0);
}
"#;

const UV_FS: &str = r#"#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 v_uv;
uniform sampler2D u_tex;
uniform vec4 u_mult;
uniform vec4 u_add;
uniform int u_unmult;
uniform int u_shape;
uniform float u_focal;
uniform int u_repeat;
uniform int u_interp;

float find_t(vec2 uv) {
    if (u_shape == 1) {
        return uv.x;
    }
    if (u_shape == 2) {
        return length(uv * 2.0 - 1.0);
    }
    vec2 p = uv * 2.0 - 1.0;
    vec2 d = vec2(u_focal, 0.0) - p;
    float l = length(d);
    d = d / l;
    return l / (sqrt(max(1.0 - u_focal * u_focal * d.y * d.y, 0.0)) + u_focal * d.x);
}

void main() {
    vec4 c;
    if (u_shape == 0) {
        c = texture2D(u_tex, v_uv);
    } else {
        float t = find_t(v_uv);
        if (u_repeat == 1) {
            t = clamp(t, 0.0, 1.0);
        } else if (u_repeat == 2) {
            if (t < 0.0) { t = -t; }
            if (mod(floor(t), 2.0) < 0.5) {
                t = fract(t);
            } else {
                t = 1.0 - fract(t);
            }
        } else if (u_repeat == 3) {
            t = fract(t);
        }
        c = texture2D(u_tex, vec2(t, 0.5));
        if (u_interp == 1) {
            c = vec4(pow(c.rgb, vec3(1.0 / 2.2)), c.a);
        }
    }
    if (u_unmult == 1 && c.a > 0.0) {
        c = vec4(c.rgb / c.a, c.a);
    }
    vec4 o = clamp(c * u_mult + u_add, 0.0, 1.0);
    float a = clamp(o.a, 0.0, 1.0);
    gl_FragColor = vec4(o.rgb * a, a);
}
"#;

fn mvp(matrix: &Matrix, w: f32, h: f32) -> [f32; 9] {
    let tx = matrix.tx.to_pixels() as f32;
    let ty = matrix.ty.to_pixels() as f32;
    [
        2.0 * matrix.a / w,
        -2.0 * matrix.b / h,
        0.0,
        2.0 * matrix.c / w,
        -2.0 * matrix.d / h,
        0.0,
        2.0 * tx / w - 1.0,
        -2.0 * ty / h + 1.0,
        1.0,
    ]
}

const IDENTITY_MVP: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

fn set_premult_blend() {
    unsafe {
        // Enables as well: blit temporarily disables blending, and apply_blend
        // relies on this restoring the normal premultiplied state.
        glEnable(GL_BLEND);
        glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
        glBlendEquationSeparate(GL_FUNC_ADD, GL_FUNC_ADD);
    }
}

fn apply_blend(mode: &RenderBlendMode) {
    let (cr, cg, ar, ag, eq) = match mode {
        RenderBlendMode::Builtin(BlendMode::Normal | BlendMode::Layer) => {
            set_premult_blend();
            return;
        }
        RenderBlendMode::Builtin(BlendMode::Add) => {
            (GL_ONE, GL_ONE, GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_FUNC_ADD)
        }
        RenderBlendMode::Builtin(BlendMode::Subtract) => (
            GL_ONE,
            GL_ONE,
            GL_SRC_ALPHA,
            GL_ONE_MINUS_SRC_ALPHA,
            GL_FUNC_REVERSE_SUBTRACT,
        ),
        RenderBlendMode::Builtin(BlendMode::Screen) => (
            GL_ONE,
            GL_ONE_MINUS_SRC_COLOR,
            GL_SRC_ALPHA,
            GL_ONE_MINUS_SRC_ALPHA,
            GL_FUNC_ADD,
        ),
        RenderBlendMode::Builtin(BlendMode::Lighten) => {
            (GL_ONE, GL_ONE, GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_MAX)
        }
        RenderBlendMode::Builtin(BlendMode::Darken) => {
            (GL_ONE, GL_ONE, GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_MIN)
        }
        RenderBlendMode::Builtin(BlendMode::Multiply) => (
            GL_DST_COLOR,
            GL_ONE_MINUS_SRC_ALPHA,
            GL_SRC_ALPHA,
            GL_ONE_MINUS_SRC_ALPHA,
            GL_FUNC_ADD,
        ),
        RenderBlendMode::Builtin(
            BlendMode::Difference
            | BlendMode::Invert
            | BlendMode::Alpha
            | BlendMode::Erase
            | BlendMode::Overlay
            | BlendMode::HardLight,
        )
        | RenderBlendMode::Shader(_) => {
            set_premult_blend();
            return;
        }
    };
    unsafe {
        glBlendFuncSeparate(cr, cg, ar, ag);
        glBlendEquationSeparate(eq, GL_FUNC_ADD);
    }
}

#[derive(Debug)]
enum DrawKind {
    Color,
    Gradient {
        tex: u32,
        shape: i32,
        focal: f32,
        repeat: i32,
        interp: i32,
    },
    Bitmap {
        tex: u32,
        tex_w: u32,
        tex_h: u32,
        smoothing: bool,
        repeating: bool,
        pow2: bool,
    },
}

#[derive(Debug)]
struct GpuDraw {
    vbo: u32,
    ibo: u32,
    index_count: u32,
    mask_index_count: u32,
    u32_indices: bool,
    kind: DrawKind,
    first_vert: [f32; 6],
    first_idx: [u32; 6],
}

#[derive(Debug)]
pub struct GlesShape {
    draws: Vec<GpuDraw>,
}

impl ShapeHandleImpl for GlesShape {}

#[derive(Debug)]
pub struct GlesBitmap {
    tex: u32,
    width: u32,
    height: u32,
}

impl BitmapHandleImpl for GlesBitmap {}

fn transform_uv(m: &[[f32; 3]; 3], x: f32, y: f32) -> [f32; 2] {
    [
        m[0][0] * x + m[1][0] * y + m[2][0],
        m[0][1] * x + m[1][1] * y + m[2][1],
    ]
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> u8 {
    (a + (b - a) * t).clamp(0.0, 255.0) as u8
}

unsafe fn upload_gradient_lut(g: &tessellator::Gradient) -> u32 {
    let mut colors = [0u8; GRADIENT_SIZE * 4];
    if !g.records.is_empty() {
        let convert = |c: f32| {
            if g.interpolation == GradientInterpolation::LinearRgb {
                srgb_to_linear(c / 255.0) * 255.0
            } else {
                c
            }
        };
        let mut last = 0usize;
        for t in 0..GRADIENT_SIZE {
            if last + 1 < g.records.len() && t > g.records[last + 1].ratio as usize {
                last += 1;
            }
            let next = (last + 1).min(g.records.len() - 1);
            let last_record = &g.records[last];
            let next_record = &g.records[next];
            let a = if t <= last_record.ratio as usize
                || last_record.ratio == next_record.ratio
            {
                0.0
            } else if t > next_record.ratio as usize {
                1.0
            } else {
                (t as f32 - last_record.ratio as f32)
                    / (next_record.ratio as f32 - last_record.ratio as f32)
            };
            colors[t * 4] = lerp(
                convert(last_record.color.r as f32),
                convert(next_record.color.r as f32),
                a,
            );
            colors[t * 4 + 1] = lerp(
                convert(last_record.color.g as f32),
                convert(next_record.color.g as f32),
                a,
            );
            colors[t * 4 + 2] = lerp(
                convert(last_record.color.b as f32),
                convert(next_record.color.b as f32),
                a,
            );
            colors[t * 4 + 3] = lerp(
                last_record.color.a as f32,
                next_record.color.a as f32,
                a,
            );
        }
    }
    let mut tex = 0u32;
    glGenTextures(1, &mut tex);
    glBindTexture(GL_TEXTURE_2D, tex);
    glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
    glTexImage2D(
        GL_TEXTURE_2D,
        0,
        GL_RGBA as i32,
        GRADIENT_SIZE as i32,
        1,
        0,
        GL_RGBA,
        GL_UNSIGNED_BYTE,
        colors.as_ptr() as *const c_void,
    );
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as i32);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as i32);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_REPEAT as i32);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as i32);
    tex
}

fn upload_indices(idx: &[u32], u32_ok: bool) -> Option<(u32, u32, u32)> {
    let mut ibo = 0u32;
    unsafe {
        glGenBuffers(1, &mut ibo);
        glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, ibo);
        if u32_ok {
            glBufferData(
                GL_ELEMENT_ARRAY_BUFFER,
                std::mem::size_of_val(idx) as isize,
                idx.as_ptr() as *const c_void,
                GL_STATIC_DRAW,
            );
            Some((ibo, GL_UNSIGNED_INT, idx.len() as u32))
        } else {
            if idx.iter().any(|&i| i > u32::from(u16::MAX)) {
                log_line("## gles: index >65535 without OES_element_index_uint, draw skipped");
                glDeleteBuffers(1, &ibo);
                return None;
            }
            let conv: Vec<u16> = idx.iter().map(|&i| i as u16).collect();
            glBufferData(
                GL_ELEMENT_ARRAY_BUFFER,
                std::mem::size_of_val(&conv[..]) as isize,
                conv.as_ptr() as *const c_void,
                GL_STATIC_DRAW,
            );
            Some((ibo, GL_UNSIGNED_SHORT, conv.len() as u32))
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum MaskState {
    NoMask,
    WriteMask,
    TestMask,
}

struct Handler<'a> {
    color: ColorProg,
    uv: UvProg,
    quad: &'a Quad,
    w: f32,
    h: f32,
    num_masks: u32,
    mask_state: MaskState,
    last_prog: u32,
}

impl<'a> Handler<'a> {
    fn new(color: ColorProg, uv: UvProg, quad: &'a Quad, w: f32, h: f32) -> Self {
        set_premult_blend();
        unsafe {
            glDisable(GL_STENCIL_TEST);
            glColorMask(1, 1, 1, 1);
            glStencilMask(0xFF);
            glDisable(GL_DEPTH_TEST);
            glDisable(GL_CULL_FACE);
            glViewport(0, 0, w as i32, h as i32);
        }
        Self {
            color,
            uv,
            quad,
            w,
            h,
            num_masks: 0,
            mask_state: MaskState::NoMask,
            last_prog: 0,
        }
    }

    unsafe fn use_prog(&mut self, p: u32) {
        if self.last_prog != p {
            glUseProgram(p);
            self.last_prog = p;
        }
    }

    unsafe fn bind_quad_arrays(&self, stride: i32, uv_offset: Option<i32>) {
        glVertexAttribPointer(0, 2, GL_FLOAT, 0, stride, std::ptr::null());
        glEnableVertexAttribArray(0);
        match uv_offset {
            Some(off) => {
                glVertexAttribPointer(1, 2, GL_FLOAT, 0, stride, off as isize as *const c_void);
            }
            None => {
                glVertexAttribPointer(1, 4, GL_FLOAT, 0, stride, 8isize as *const c_void);
            }
        }
        glEnableVertexAttribArray(1);
    }

    fn target_defaults(&mut self) {
        set_premult_blend();
        unsafe {
            glDisable(GL_STENCIL_TEST);
            glColorMask(1, 1, 1, 1);
            glStencilMask(0xFF);
            glViewport(0, 0, self.w as i32, self.h as i32);
        }
        self.num_masks = 0;
        self.mask_state = MaskState::NoMask;
    }

    fn draw_color(&mut self, vbo: u32, ibo: u32, count: u32, ty: u32, mvp_m: &[f32; 9], ct: &ColorTransform) {
        unsafe {
            self.use_prog(self.color.prog);
            let m = ct.mult_rgba_normalized();
            let a = ct.add_rgba_normalized();
            glUniformMatrix3fv(self.color.u_mvp, 1, 0, mvp_m.as_ptr());
            glUniform4fv(self.color.u_mult, 1, m.as_ptr());
            glUniform4fv(self.color.u_add, 1, a.as_ptr());
            glBindBuffer(GL_ARRAY_BUFFER, vbo);
            self.bind_quad_arrays(24, None);
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, ibo);
            glDrawElements(GL_TRIANGLES, count as i32, ty, std::ptr::null());
        }
    }

    fn draw_uv(
        &mut self,
        vbo: u32,
        ibo: u32,
        count: u32,
        ty: u32,
        mvp_m: &[f32; 9],
        ct: &ColorTransform,
        tex: u32,
        unmult: i32,
        shape: i32,
        focal: f32,
        repeat: i32,
        interp: i32,
        smooth: bool,
        wrap_repeat: bool,
    ) {
        unsafe {
            self.use_prog(self.uv.prog);
            let m = ct.mult_rgba_normalized();
            let a = ct.add_rgba_normalized();
            glUniformMatrix3fv(self.uv.u_mvp, 1, 0, mvp_m.as_ptr());
            glUniform4fv(self.uv.u_mult, 1, m.as_ptr());
            glUniform4fv(self.uv.u_add, 1, a.as_ptr());
            glUniform1i(self.uv.u_tex, 0);
            glUniform1i(self.uv.u_unmult, unmult);
            glUniform1i(self.uv.u_shape, shape);
            glUniform1f(self.uv.u_focal, focal);
            glUniform1i(self.uv.u_repeat, repeat);
            glUniform1i(self.uv.u_interp, interp);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, tex);
            let filt = if smooth { GL_LINEAR } else { GL_NEAREST };
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filt as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filt as i32);
            let wrap = if wrap_repeat { GL_REPEAT } else { GL_CLAMP_TO_EDGE };
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, wrap as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, wrap as i32);
            glBindBuffer(GL_ARRAY_BUFFER, vbo);
            self.bind_quad_arrays(16, Some(8));
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, ibo);
            glDrawElements(GL_TRIANGLES, count as i32, ty, std::ptr::null());
        }
    }
}

impl CommandHandler for Handler<'_> {
    fn render_bitmap(
        &mut self,
        bitmap: BitmapHandle,
        transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    ) {
        let Some(gb) = (bitmap.0.as_ref() as &dyn Any).downcast_ref::<GlesBitmap>() else {
            log_line("## gles: unknown bitmap handle in render_bitmap");
            return;
        };
        let mut matrix = transform.matrix;
        pixel_snapping.apply(&mut matrix);
        matrix *= Matrix::scale(region.width() as f32, region.height() as f32);
        let (u0, u1, v0, v1) = (
            region.x_min as f32 / gb.width.max(1) as f32,
            region.x_max as f32 / gb.width.max(1) as f32,
            region.y_min as f32 / gb.height.max(1) as f32,
            region.y_max as f32 / gb.height.max(1) as f32,
        );
        let verts: [f32; 16] = [
            0.0, 0.0, u0, v0, //
            1.0, 0.0, u1, v0, //
            0.0, 1.0, u0, v1, //
            1.0, 1.0, u1, v1,
        ];
        unsafe {
            glBindBuffer(GL_ARRAY_BUFFER, self.quad.scratch_vbo);
            glBufferData(
                GL_ARRAY_BUFFER,
                std::mem::size_of_val(&verts) as isize,
                verts.as_ptr() as *const c_void,
                GL_DYNAMIC_DRAW,
            );
        }
        let m = mvp(&matrix, self.w, self.h);
        self.draw_uv(
            self.quad.scratch_vbo,
            self.quad.ibo,
            6,
            GL_UNSIGNED_SHORT,
            &m,
            &transform.color_transform,
            gb.tex,
            1,
            0,
            0.0,
            1,
            0,
            smoothing,
            false,
        );
    }

    fn render_stage3d(&mut self, _bitmap: BitmapHandle, _transform: Transform) {
        // Stage3D is unsupported (create_context3d errors); nothing to draw.
    }

    fn render_shape(&mut self, shape: ShapeHandle, transform: Transform) {
        let Some(mesh) = (shape.0.as_ref() as &dyn Any).downcast_ref::<GlesShape>() else {
            log_line("## gles: unknown shape handle");
            return;
        };
        use std::sync::atomic::{AtomicU32, Ordering};
        static SHAPE_LOGS: AtomicU32 = AtomicU32::new(0);
        if SHAPE_LOGS.fetch_add(1, Ordering::Relaxed) < 4 {
            let m = transform.matrix;
            let mut dbg = format!(
                "## gles_shape{} a={:.3} b={:.3} c={:.3} d={:.3} tx={:.1}px ty={:.1}px n={}",
                SHAPE_LOGS.load(Ordering::Relaxed),
                m.a,
                m.b,
                m.c,
                m.d,
                m.tx.to_pixels(),
                m.ty.to_pixels(),
                mesh.draws.len()
            );
            for (i, draw) in mesh.draws.iter().enumerate() {
                dbg.push_str(&format!(
                    " |d{}: n={} mask={} v0=({:.0},{:.0},{:.1},{:.1},{:.1},{:.1}) i=({},{},{})",
                    i,
                    draw.index_count,
                    draw.mask_index_count,
                    draw.first_vert[0],
                    draw.first_vert[1],
                    draw.first_vert[2],
                    draw.first_vert[3],
                    draw.first_vert[4],
                    draw.first_vert[5],
                    draw.first_idx[0],
                    draw.first_idx[1],
                    draw.first_idx[2],
                ));
            }
            log_line(&dbg);
        }
        let m = mvp(&transform.matrix, self.w, self.h);
        for draw in &mesh.draws {
            let count = if self.mask_state == MaskState::WriteMask {
                if draw.mask_index_count == 0 {
                    continue;
                }
                draw.mask_index_count
            } else {
                draw.index_count
            };
            match &draw.kind {
                DrawKind::Color => {
                    self.draw_color(
                        draw.vbo,
                        draw.ibo,
                        count,
                        draw.u32_indices.then_some(GL_UNSIGNED_INT).unwrap_or(GL_UNSIGNED_SHORT),
                        &m,
                        &transform.color_transform,
                    );
                }
                DrawKind::Gradient {
                    tex,
                    shape,
                    focal,
                    repeat,
                    interp,
                } => {
                    self.draw_uv(
                        draw.vbo,
                        draw.ibo,
                        count,
                        if draw.u32_indices { GL_UNSIGNED_INT } else { GL_UNSIGNED_SHORT },
                        &m,
                        &transform.color_transform,
                        *tex,
                        0,
                        *shape,
                        *focal,
                        *repeat,
                        *interp,
                        true,
                        false,
                    );
                }
                DrawKind::Bitmap {
                    tex,
                    tex_w: _,
                    tex_h: _,
                    smoothing,
                    repeating,
                    pow2,
                } => {
                    self.draw_uv(
                        draw.vbo,
                        draw.ibo,
                        count,
                        if draw.u32_indices { GL_UNSIGNED_INT } else { GL_UNSIGNED_SHORT },
                        &m,
                        &transform.color_transform,
                        *tex,
                        1,
                        0,
                        0.0,
                        1,
                        0,
                        *smoothing,
                        *repeating && *pow2,
                    );
                }
            }
        }
    }

    fn render_alpha_mask(&mut self, maskee_commands: CommandList, _mask_commands: CommandList) {
        // Approximation: draw maskee unmasked (filters/alpha-masks unsupported v1).
        maskee_commands.execute(self);
    }

    fn draw_rect(&mut self, color: Color, matrix: Matrix) {
        let ct = ColorTransform::multiply_from(color);
        let m = mvp(&matrix, self.w, self.h);
        self.draw_color(
            self.quad.color_vbo,
            self.quad.ibo,
            6,
            GL_UNSIGNED_SHORT,
            &m,
            &ct,
        );
    }

    fn draw_line(&mut self, color: Color, matrix: Matrix) {
        emulate_line(self, color, matrix);
    }

    fn draw_line_rect(&mut self, color: Color, matrix: Matrix) {
        emulate_line_rect(self, color, matrix);
    }

    fn push_mask(&mut self) {
        self.num_masks += 1;
        self.mask_state = MaskState::WriteMask;
        let level = self.num_masks as i32;
        unsafe {
            glEnable(GL_STENCIL_TEST);
            glStencilMask(0xFF);
            glColorMask(0, 0, 0, 0);
            // Compare against the parent level (0 when top-level), INCR on pass.
            // Overlapping mask geometry can't double-increment: pixels already
            // at `level` fail the compare and stay put.
            glStencilFunc(GL_EQUAL, level - 1, 0xFF);
            glStencilOp(GL_KEEP, GL_KEEP, GL_INCR);
        }
    }

    fn activate_mask(&mut self) {
        debug_assert!(self.num_masks > 0 && self.mask_state == MaskState::WriteMask);
        self.mask_state = MaskState::TestMask;
        let level = self.num_masks as i32;
        unsafe {
            glColorMask(1, 1, 1, 1);
            glStencilFunc(GL_EQUAL, level, 0xFF);
            glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
        }
    }

    fn deactivate_mask(&mut self) {
        debug_assert!(self.num_masks > 0 && self.mask_state == MaskState::TestMask);
        let level = self.num_masks as i32;
        unsafe {
            // Fullscreen DECR where stencil == level restores the parent value
            // (level-1), leaving other levels untouched.
            glColorMask(0, 0, 0, 0);
            glStencilFunc(GL_EQUAL, level, 0xFF);
            glStencilOp(GL_KEEP, GL_KEEP, GL_DECR);
            self.use_prog(self.color.prog);
            glUniformMatrix3fv(self.color.u_mvp, 1, 0, IDENTITY_MVP.as_ptr());
            let one = [1.0f32; 4];
            let zero = [0.0f32; 4];
            glUniform4fv(self.color.u_mult, 1, one.as_ptr());
            glUniform4fv(self.color.u_add, 1, zero.as_ptr());
            glBindBuffer(GL_ARRAY_BUFFER, self.quad.clip_vbo);
            self.bind_quad_arrays(24, None);
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, self.quad.ibo);
            glDrawElements(GL_TRIANGLES, 6, GL_UNSIGNED_SHORT, std::ptr::null());
            glColorMask(1, 1, 1, 1);
            glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
        }
    }

    fn pop_mask(&mut self) {
        debug_assert!(self.num_masks > 0);
        self.num_masks -= 1;
        if self.num_masks == 0 {
            self.mask_state = MaskState::NoMask;
            unsafe {
                glDisable(GL_STENCIL_TEST);
            }
        } else {
            self.mask_state = MaskState::TestMask;
            unsafe {
                glStencilFunc(GL_EQUAL, self.num_masks as i32, 0xFF);
                glStencilOp(GL_KEEP, GL_KEEP, GL_KEEP);
            }
        }
    }

    fn blend(&mut self, commands: CommandList, blend_mode: RenderBlendMode) {
        apply_blend(&blend_mode);
        commands.execute(self);
        set_premult_blend();
    }
}

pub struct IosGlesRenderer {
    dims: ViewportDimensions,
    ctx: objc2::rc::Retained<AnyObject>,
    fbo: u32,
    color_rb: u32,
    drawable_w: i32,
    drawable_h: i32,
    pot_w: i32,
    pot_h: i32,
    view: objc2::rc::Retained<AnyObject>,
    color_prog: ColorProg,
    uv_prog: UvProg,
    blit: BlitProg,
    ss_fbo: u32,
    ss_tex: u32,
    quad: Quad,
    tess: ShapeTessellator,
    index_u32: bool,
    frame_no: u32,
    debug_info: Cow<'static, str>,
}

impl IosGlesRenderer {
    pub fn new(view: objc2::rc::Retained<AnyObject>, ss: f32) -> Result<Self, String> {
        unsafe {
            // EAGLRenderingAPI: kEAGLRenderingAPIOpenGLES2 == 2 (C enum, no symbol).
            let api: u32 = 2;
            let ctx: objc2::rc::Retained<AnyObject> = {
                let raw: *mut AnyObject = msg_send![class!(EAGLContext), alloc];
                if raw.is_null() {
                    return Err("EAGLContext alloc failed".to_string());
                }
                let raw2: *mut AnyObject = msg_send![raw, initWithAPI: api];
                objc2::rc::Retained::from_raw(raw2).ok_or("EAGLContext initWithAPI failed")?
            };
            let ok: objc2::runtime::Bool =
                msg_send![class!(EAGLContext), setCurrentContext: &*ctx];
            if !ok.as_bool() {
                return Err("setCurrentContext failed".to_string());
            }

            let layer: *mut AnyObject = msg_send![&*view, layer];

            let mut fbo = 0u32;
            glGenFramebuffers(1, &mut fbo);
            glBindFramebuffer(GL_FRAMEBUFFER, fbo);

            let mut color_rb = 0u32;
            glGenRenderbuffers(1, &mut color_rb);
            glBindRenderbuffer(GL_RENDERBUFFER, color_rb);
            let ok: objc2::runtime::Bool = msg_send![&*ctx,
                renderbufferStorage: GL_RENDERBUFFER,
                fromDrawable: layer
            ];
            if !ok.as_bool() {
                return Err("renderbufferStorage:fromDrawable: failed".to_string());
            }
            let mut w = 0i32;
            let mut h = 0i32;
            glGetRenderbufferParameteriv(GL_RENDERBUFFER, GL_RENDERBUFFER_WIDTH, &mut w);
            glGetRenderbufferParameteriv(GL_RENDERBUFFER, GL_RENDERBUFFER_HEIGHT, &mut h);
            if w <= 0 || h <= 0 {
                return Err(format!("bad drawable size {w}x{h}"));
            }
            // Supersampled offscreen surface: next power of two per axis,
            // clamped to the driver's max texture size. A fixed 2048x2048
            // clipped the top of retina iPads (1536x2048 -> viewport
            // 1920x2560), which showed up as a broken top half of the screen.
            let mut max_tex = 2048i32;
            glGetIntegerv(0x0D33 /* GL_MAX_TEXTURE_SIZE */, &mut max_tex);
            let need_w = ((w as f32) * ss).ceil() as i32;
            let need_h = ((h as f32) * ss).ceil() as i32;
            fn next_pot(v: i32) -> i32 {
                let mut p = 64;
                while p < v {
                    p <<= 1;
                }
                p
            }
            let pot_w = next_pot(need_w.max(1)).min(max_tex.max(64));
            let pot_h = next_pot(need_h.max(1)).min(max_tex.max(64));
            let view_keep = view.clone();
            glFramebufferRenderbuffer(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_RENDERBUFFER,
                color_rb,
            );

            let mut stencil_rb = 0u32;
            glGenRenderbuffers(1, &mut stencil_rb);
            glBindRenderbuffer(GL_RENDERBUFFER, stencil_rb);
            glRenderbufferStorage(GL_RENDERBUFFER, GL_STENCIL_INDEX8, w, h);
            glFramebufferRenderbuffer(
                GL_FRAMEBUFFER,
                GL_STENCIL_ATTACHMENT,
                GL_RENDERBUFFER,
                stencil_rb,
            );

            let status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            if status != GL_FRAMEBUFFER_COMPLETE {
                return Err(format!("FBO incomplete: 0x{status:04x}"));
            }

            glDisable(GL_DEPTH_TEST);
            glDisable(GL_CULL_FACE);
            glDisable(GL_SCISSOR_TEST);
            glDisable(GL_STENCIL_TEST);
            glEnable(GL_BLEND);
            set_premult_blend();
            glColorMask(1, 1, 1, 1);
            glStencilMask(0xFF);
            glClearColor(1.0, 1.0, 1.0, 1.0);
            glClearStencil(0);
            glClear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
            glViewport(0, 0, w, h);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);

            let color_src = link_program(COLOR_VS, COLOR_FS).map_err(|e| format!("color prog: {e}"))?;
            let uv_src = link_program(UV_VS, UV_FS).map_err(|e| format!("uv prog: {e}"))?;
            let color_prog = ColorProg {
                prog: color_src,
                u_mvp: uniform(color_src, "u_mvp"),
                u_mult: uniform(color_src, "u_mult"),
                u_add: uniform(color_src, "u_add"),
            };
            glUseProgram(color_src);
            let uv_prog = UvProg {
                prog: uv_src,
                u_mvp: uniform(uv_src, "u_mvp"),
                u_mult: uniform(uv_src, "u_mult"),
                u_add: uniform(uv_src, "u_add"),
                u_tex: uniform(uv_src, "u_tex"),
                u_unmult: uniform(uv_src, "u_unmult"),
                u_shape: uniform(uv_src, "u_shape"),
                u_focal: uniform(uv_src, "u_focal"),
                u_repeat: uniform(uv_src, "u_repeat"),
                u_interp: uniform(uv_src, "u_interp"),
            };
            glUseProgram(uv_src);
            glUniform1i(uv_prog.u_tex, 0);
            glUseProgram(0);

            // Unit quads.
            let white = [1.0f32, 1.0, 1.0, 1.0];
            let color_verts: [f32; 24] = [
                0.0, 0.0, white[0], white[1], white[2], white[3], //
                1.0, 0.0, white[0], white[1], white[2], white[3], //
                0.0, 1.0, white[0], white[1], white[2], white[3], //
                1.0, 1.0, white[0], white[1], white[2], white[3],
            ];
            let clip_verts: [f32; 24] = [
                -1.0, -1.0, white[0], white[1], white[2], white[3], //
                1.0, -1.0, white[0], white[1], white[2], white[3], //
                -1.0, 1.0, white[0], white[1], white[2], white[3], //
                1.0, 1.0, white[0], white[1], white[2], white[3],
            ];
            let color_vbo = make_vbo(&color_verts);
            let clip_vbo = make_vbo(&clip_verts);
            let mut scratch_vbo = 0u32;
            glGenBuffers(1, &mut scratch_vbo);
            let ibo = make_quad();

            let blit_src =
                link_program(BLIT_VS, BLIT_FS).map_err(|e| format!("blit prog: {e}"))?;
            let blit = BlitProg {
                prog: blit_src,
                u_tex: uniform(blit_src, "u_tex"),
                u_ss: uniform(blit_src, "u_ss"),
            };

            // Supersampling: render at dims (drawable * SS) into a POT
            // texture FBO (ES2 framebuffer attachments must be power-of-two
            // on this driver), then blit down to the drawable with LINEAR
            // filtering so text/vector edges land much sharper on screen.
            let mut ss_tex = 0u32;
            let mut ss_fbo = 0u32;
            let mut ss_stencil = 0u32;
            glGenTextures(1, &mut ss_tex);
            glBindTexture(GL_TEXTURE_2D, ss_tex);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as i32);
            glTexImage2D(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as i32,
                pot_w,
                pot_h,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            glGenFramebuffers(1, &mut ss_fbo);
            glBindFramebuffer(GL_FRAMEBUFFER, ss_fbo);
            glFramebufferTexture2D(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                ss_tex,
                0,
            );
            glGenRenderbuffers(1, &mut ss_stencil);
            glBindRenderbuffer(GL_RENDERBUFFER, ss_stencil);
            glRenderbufferStorage(GL_RENDERBUFFER, GL_STENCIL_INDEX8, pot_w, pot_h);
            glFramebufferRenderbuffer(
                GL_FRAMEBUFFER,
                GL_STENCIL_ATTACHMENT,
                GL_RENDERBUFFER,
                ss_stencil,
            );
            let ss_status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            let ss_ok = ss_status == GL_FRAMEBUFFER_COMPLETE;
            if !ss_ok {
                log_line(&format!(
                    "## gles: ss FBO incomplete 0x{ss_status:04x}, supersampling off"
                ));
                glDeleteFramebuffers(1, &ss_fbo);
                glDeleteRenderbuffers(1, &ss_stencil);
                glDeleteTextures(1, &ss_tex);
                ss_fbo = 0;
                ss_tex = 0;
            }
            // Restore the drawable binding used by present/screenshot paths.
            glBindFramebuffer(GL_FRAMEBUFFER, fbo);
            glBindRenderbuffer(GL_RENDERBUFFER, color_rb);
            if ss_ok {
                log_line(&format!(
                    "## gles_ss on pot={pot_w}x{pot_h} drawable={w}x{h} ss={need_w}x{need_h} max={max_tex} clipped={}",
                    need_w > pot_w || need_h > pot_h
                ));
            } else {
                log_line("## gles_ss off");
            }
            glUseProgram(0);

            let ext = glGetString(GL_EXTENSIONS);
            let ext_str = if ext.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(ext as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            };
            let index_u32 = ext_str.contains("OES_element_index_uint");
            let renderer = cstr_get(GL_RENDERER);
            let vendor = cstr_get(GL_VENDOR);
            let version = cstr_get(GL_VERSION);
            log_line(&format!(
                "## gles_init ok {w}x{h} fbo={fbo} u32idx={index_u32} stenc={stencil_rb}"
            ));
            log_line(&format!("## gles_gl: {vendor} / {renderer} / {version}"));
            log_line(&format!(
                "## gles_exts: u32idx={} npot={} packed_ds={} ext_count={}",
                index_u32,
                ext_str.contains("GL_OES_texture_npot"),
                ext_str.contains("GL_OES_packed_depth_stencil"),
                ext_str.split_whitespace().count()
            ));
            gl_err("init");

            Ok(Self {
                dims: ViewportDimensions {
                    width: 320,
                    height: 480,
                    scale_factor: 1.0,
                },
                ctx,
                fbo,
                color_rb,
                drawable_w: w,
                drawable_h: h,
                pot_w,
                pot_h,
                view: view_keep,
                color_prog,
                uv_prog,
                blit,
                ss_fbo,
                ss_tex,
                quad: Quad {
                    color_vbo,
                    clip_vbo,
                    scratch_vbo,
                    ibo,
                },
                tess: ShapeTessellator::new(),
                index_u32,
                frame_no: 0,
                debug_info: Cow::Owned(format!("OpenGL ES 2.0 (EAGL): {renderer}")),
            })
        }
    }

    /// Reattach the drawable after returning from the background, then rebind
    /// the FBO/color renderbuffer pair so the next presentRenderbuffer works.
    pub fn resume_surface(&mut self) {
        self.make_current();
        unsafe {
            let layer: *mut AnyObject = msg_send![&*self.view, layer];
            glBindRenderbuffer(GL_RENDERBUFFER, self.color_rb);
            let ok: objc2::runtime::Bool = msg_send![&*self.ctx,
                renderbufferStorage: GL_RENDERBUFFER,
                fromDrawable: layer
            ];
            let mut w = 0i32;
            let mut h = 0i32;
            glGetRenderbufferParameteriv(GL_RENDERBUFFER, GL_RENDERBUFFER_WIDTH, &mut w);
            glGetRenderbufferParameteriv(GL_RENDERBUFFER, GL_RENDERBUFFER_HEIGHT, &mut h);
            let resized = w > 0 && h > 0 && (w != self.drawable_w || h != self.drawable_h);
            if resized {
                self.drawable_w = w;
                self.drawable_h = h;
            }
            glBindFramebuffer(GL_FRAMEBUFFER, self.fbo);
            glBindRenderbuffer(GL_RENDERBUFFER, self.color_rb);
            let st = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            log_line(&format!(
                "## gles_resume storage_ok={} rb={w}x{h} drawable={}x{} fbo=0x{st:04x}{}",
                ok.as_bool(),
                self.drawable_w,
                self.drawable_h,
                if resized { " resized" } else { "" }
            ));
        }
    }

    fn make_current(&self) {
        unsafe {
            let ok: objc2::runtime::Bool =
                msg_send![class!(EAGLContext), setCurrentContext: &*self.ctx];
            if !ok.as_bool() {
                log_line("## gles: setCurrentContext failed");
            }
        }
    }

    fn register_shape_inner(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> ShapeHandle {
        self.make_current();
        unsafe {
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
        }
        let mesh = self
            .tess
            .tessellate_shape_with_scale(shape, bitmap_source, scale);
        let mut gradient_texs = Vec::with_capacity(mesh.gradients.len());
        for g in &mesh.gradients {
            gradient_texs.push(unsafe { upload_gradient_lut(g) });
        }
        let mut draws = Vec::with_capacity(mesh.draws.len());
        for draw in mesh.draws {
            let kind = match &draw.draw_type {
                tessellator::DrawType::Color => DrawKind::Color,
                tessellator::DrawType::Gradient { .. } => {
                    let gradient_index = match &draw.draw_type {
                        tessellator::DrawType::Gradient { gradient, .. } => *gradient,
                        _ => unreachable!(),
                    };
                    let Some(&tex) = gradient_texs.get(gradient_index) else {
                        continue;
                    };
                    let Some(g) = mesh.gradients.get(gradient_index) else {
                        continue;
                    };
                    DrawKind::Gradient {
                        tex,
                        shape: match g.gradient_type {
                            GradientType::Linear => 1,
                            GradientType::Radial => 2,
                            GradientType::Focal => 3,
                        },
                        focal: g.focal_point.to_f32().clamp(-0.98, 0.98),
                        repeat: match g.repeat_mode {
                            GradientSpread::Pad => 1,
                            GradientSpread::Reflect => 2,
                            GradientSpread::Repeat => 3,
                        },
                        interp: (g.interpolation == GradientInterpolation::LinearRgb) as i32,
                    }
                }
                tessellator::DrawType::Bitmap(bm) => {
                    let Some(handle) = bitmap_source.bitmap_handle(bm.bitmap_id, self) else {
                        log_line(&format!(
                            "## gles: missing bitmap id {} in shape",
                            bm.bitmap_id
                        ));
                        continue;
                    };
                    let Some(gb) = (handle.0.as_ref() as &dyn Any).downcast_ref::<GlesBitmap>()
                    else {
                        continue;
                    };
                    DrawKind::Bitmap {
                        tex: gb.tex,
                        tex_w: gb.width,
                        tex_h: gb.height,
                        smoothing: bm.is_smoothed,
                        repeating: bm.is_repeating,
                        pow2: gb.width.is_power_of_two() && gb.height.is_power_of_two(),
                    }
                }
            };

            let u32_ok = self.index_u32;
            let mut first_vert = [0f32; 6];
            let mut first_idx = [0u32; 6];
            let (vbo, ibo, index_count, u32_indices, flat_for_dbg) = match &draw.draw_type {
                tessellator::DrawType::Color => {
                    let mut verts = Vec::with_capacity(draw.vertices.len());
                    for v in &draw.vertices {
                        verts.push([
                            v.x,
                            v.y,
                            v.color.r as f32 / 255.0,
                            v.color.g as f32 / 255.0,
                            v.color.b as f32 / 255.0,
                            v.color.a as f32 / 255.0,
                        ]);
                    }
                    let flat: Vec<f32> = verts.iter().flatten().copied().collect();
                    let vbo = unsafe { make_vbo(&flat) };
                    let Some((ibo, ty, count)) = upload_indices(&draw.indices, u32_ok) else {
                        continue;
                    };
                    (vbo, ibo, count, ty == GL_UNSIGNED_INT, flat)
                }
                tessellator::DrawType::Gradient { matrix, .. } => {
                    let mut verts = Vec::with_capacity(draw.vertices.len());
                    for v in &draw.vertices {
                        let uv = transform_uv(matrix, v.x, v.y);
                        verts.push([v.x, v.y, uv[0], uv[1]]);
                    }
                    let flat: Vec<f32> = verts.iter().flatten().copied().collect();
                    let vbo = unsafe { make_vbo(&flat) };
                    let Some((ibo, ty, count)) = upload_indices(&draw.indices, u32_ok) else {
                        continue;
                    };
                    (vbo, ibo, count, ty == GL_UNSIGNED_INT, flat)
                }
                tessellator::DrawType::Bitmap(bm) => {
                    let mut verts = Vec::with_capacity(draw.vertices.len());
                    for v in &draw.vertices {
                        let uv = transform_uv(&bm.matrix, v.x, v.y);
                        verts.push([v.x, v.y, uv[0], uv[1]]);
                    }
                    let flat: Vec<f32> = verts.iter().flatten().copied().collect();
                    let vbo = unsafe { make_vbo(&flat) };
                    let Some((ibo, ty, count)) = upload_indices(&draw.indices, u32_ok) else {
                        continue;
                    };
                    (vbo, ibo, count, ty == GL_UNSIGNED_INT, flat)
                }
            };
            if flat_for_dbg.len() >= 6 {
                first_vert.copy_from_slice(&flat_for_dbg[..6]);
            }
            for (i, idx) in draw.indices.iter().take(6).enumerate() {
                first_idx[i] = *idx;
            }
            draws.push(GpuDraw {
                vbo,
                ibo,
                index_count,
                mask_index_count: draw.mask_index_count,
                u32_indices,
                kind,
                first_vert,
                first_idx,
            });
        }
        ShapeHandle(Arc::new(GlesShape { draws }))
    }
}

unsafe fn cstr_get(name: u32) -> String {
    let p = glGetString(name);
    if p.is_null() {
        return String::new();
    }
    std::ffi::CStr::from_ptr(p as *const c_char)
        .to_string_lossy()
        .into_owned()
}

impl RenderBackend for IosGlesRenderer {
    fn viewport_dimensions(&self) -> ViewportDimensions {
        self.dims
    }

    fn set_viewport_dimensions(&mut self, dimensions: ViewportDimensions) {
        self.dims = dimensions;
    }

    fn register_shape(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
    ) -> ShapeHandle {
        self.register_shape_inner(shape, bitmap_source, 1.0)
    }

    fn register_shape_with_scale(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> ShapeHandle {
        self.register_shape_inner(shape, bitmap_source, scale)
    }

    fn render_offscreen(
        &mut self,
        _handle: BitmapHandle,
        _commands: CommandList,
        _quality: StageQuality,
        _bounds: PixelRegion,
    ) -> Option<Box<dyn SyncHandle>> {
        None
    }

    fn submit_frame(
        &mut self,
        clear: Color,
        commands: CommandList,
        cache_entries: Vec<BitmapCacheEntry>,
    ) {
        self.make_current();
        self.frame_no += 1;
        if self.frame_no == 1 {
            log_line("## gles_frame1");
        }
        let sw = self.dims.width.max(1) as f32;
        let sh = self.dims.height.max(1) as f32;
        let ss_on = self.ss_fbo != 0;
        let target = if ss_on { self.ss_fbo } else { self.fbo };
        unsafe {
            glBindFramebuffer(GL_FRAMEBUFFER, target);
            glViewport(0, 0, sw as i32, sh as i32);
            glDisable(GL_STENCIL_TEST);
            glColorMask(1, 1, 1, 1);
            glStencilMask(0xFF);
            glClearStencil(0);
            set_premult_blend();
            glClearColor(
                clear.r as f32 / 255.0,
                clear.g as f32 / 255.0,
                clear.b as f32 / 255.0,
                clear.a as f32 / 255.0,
            );
            glClear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
            gl_err("clear");
        }

        for entry in cache_entries {
            if !entry.filters.is_empty() && self.frame_no == 1 {
                log_line("## gles: entry filters skipped");
            }
            let Some(gb) = (entry.handle.0.as_ref() as &dyn Any).downcast_ref::<GlesBitmap>()
            else {
                continue;
            };
            let (tw, th) = (gb.width.max(1), gb.height.max(1));
            let mut efbo = 0u32;
            let mut erb = 0u32;
            unsafe {
                glGenFramebuffers(1, &mut efbo);
                glBindFramebuffer(GL_FRAMEBUFFER, efbo);
                glFramebufferTexture2D(
                    GL_FRAMEBUFFER,
                    GL_COLOR_ATTACHMENT0,
                    GL_TEXTURE_2D,
                    gb.tex,
                    0,
                );
                glGenRenderbuffers(1, &mut erb);
                glBindRenderbuffer(GL_RENDERBUFFER, erb);
                glRenderbufferStorage(GL_RENDERBUFFER, GL_STENCIL_INDEX8, tw as i32, th as i32);
                glFramebufferRenderbuffer(
                    GL_FRAMEBUFFER,
                    GL_STENCIL_ATTACHMENT,
                    GL_RENDERBUFFER,
                    erb,
                );
                let st = glCheckFramebufferStatus(GL_FRAMEBUFFER);
                if st != GL_FRAMEBUFFER_COMPLETE {
                    log_line(&format!("## gles: CAB FBO incomplete 0x{st:04x}"));
                    glDeleteFramebuffers(1, &efbo);
                    glDeleteRenderbuffers(1, &erb);
                    glBindFramebuffer(GL_FRAMEBUFFER, target);
                    continue;
                }
                glClearColor(
                    entry.clear.r as f32 / 255.0,
                    entry.clear.g as f32 / 255.0,
                    entry.clear.b as f32 / 255.0,
                    entry.clear.a as f32 / 255.0,
                );
                glClear(GL_COLOR_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
            }
            {
                let mut h = Handler::new(
                    self.color_prog,
                    self.uv_prog,
                    &self.quad,
                    tw as f32,
                    th as f32,
                );
                entry.commands.execute(&mut h);
            }
            unsafe {
                glDeleteFramebuffers(1, &efbo);
                glDeleteRenderbuffers(1, &erb);
                glBindFramebuffer(GL_FRAMEBUFFER, target);
                glViewport(0, 0, sw as i32, sh as i32);
            }
        }

        {
            let mut h = Handler::new(self.color_prog, self.uv_prog, &self.quad, sw, sh);
            commands.execute(&mut h);
        }

        unsafe {
            if ss_on {
                // Downsample the supersampled texture into the drawable.
                glBindFramebuffer(GL_FRAMEBUFFER, self.fbo);
                glViewport(0, 0, self.drawable_w, self.drawable_h);
                glDisable(GL_BLEND);
                glDisable(GL_STENCIL_TEST);
                glColorMask(1, 1, 1, 1);
                glUseProgram(self.blit.prog);
                let (vw, vh) = (sw as f32, sh as f32);
                let (pw, ph) = (self.pot_w as f32, self.pot_h as f32);
                let ss_uv: [f32; 4] = [
                    0.5 / pw,
                    0.5 / ph,
                    (vw - 0.5) / pw,
                    (vh - 0.5) / ph,
                ];
                glUniform4fv(self.blit.u_ss, 1, ss_uv.as_ptr());
                glUniform1i(self.blit.u_tex, 0);
                glActiveTexture(GL_TEXTURE0);
                glBindTexture(GL_TEXTURE_2D, self.ss_tex);
                glBindBuffer(GL_ARRAY_BUFFER, self.quad.color_vbo);
                glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, self.quad.ibo);
                glVertexAttribPointer(0, 2, GL_FLOAT, 0, 24, std::ptr::null());
                glEnableVertexAttribArray(0);
                glDisableVertexAttribArray(1);
                glDrawElements(GL_TRIANGLES, 6, GL_UNSIGNED_SHORT, std::ptr::null());
                glUseProgram(0);
                set_premult_blend();
                gl_err("blit");
            }
            if self.frame_no <= 8 || self.frame_no % 60 == 0 {
                // Dump the first 8 rendered frames plus every 60th so both
                // the splash and the settled game scene can be pulled off-device.
                let w = self.drawable_w;
                let h = self.drawable_h;
                glBindFramebuffer(GL_FRAMEBUFFER, self.fbo);
                let mut buf = vec![0u8; (w * h * 4) as usize];
                glReadPixels(
                    0,
                    0,
                    w,
                    h,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    buf.as_mut_ptr() as *mut c_void,
                );
                let err = glGetError();
                let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
                for y in (0..h).rev() {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        ppm.extend_from_slice(&buf[i..i + 3]);
                    }
                }
                let mut saved = false;
                if let Some(tmp) = crate::log::log_paths().first().and_then(|p| p.parent()) {
                    saved = std::fs::write(tmp.join("shot.ppm"), &ppm).is_ok();
                }
                log_line(&format!(
                    "## shot f={} w={w} h={h} err=0x{err:04x} ok={saved}",
                    self.frame_no
                ));
            }
            if self.frame_no == 1 {
                let mut px = [0u8; 4];
                glReadPixels(
                    self.drawable_w / 2,
                    self.drawable_h / 2,
                    1,
                    1,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    px.as_mut_ptr() as *mut c_void,
                );
                log_line(&format!(
                    "## gles_px center=#{:02x}{:02x}{:02x}{:02x} err=0x{:04x}",
                    px[0],
                    px[1],
                    px[2],
                    px[3],
                    glGetError()
                ));
            }
            glFinish();
            glBindRenderbuffer(GL_RENDERBUFFER, self.color_rb);
            let ok: objc2::runtime::Bool = msg_send![&*self.ctx, presentRenderbuffer: GL_RENDERBUFFER];
            if !ok.as_bool() && self.frame_no <= 2 {
                log_line("## gles: presentRenderbuffer failed");
            }
        }
    }

    fn create_empty_texture(
        &mut self,
        width: std::num::NonZeroU32,
        height: std::num::NonZeroU32,
    ) -> Result<BitmapHandle, Error> {
        self.make_current();
        let (w, h) = (width.get(), height.get());
        if w > 4096 || h > 4096 {
            return Err(Error::TooLarge);
        }
        let tex = unsafe {
            let mut t = 0u32;
            glGenTextures(1, &mut t);
            glBindTexture(GL_TEXTURE_2D, t);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexImage2D(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as i32,
                w as i32,
                h as i32,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                std::ptr::null(),
            );
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as i32);
            t
        };
        Ok(BitmapHandle(Arc::new(GlesBitmap {
            tex,
            width: w,
            height: h,
        })))
    }

    fn register_bitmap(&mut self, bitmap: Bitmap<'_>) -> Result<BitmapHandle, Error> {
        self.make_current();
        let bmp = bitmap.to_rgba();
        let (w, h) = (bmp.width(), bmp.height());
        if w == 0 || h == 0 {
            return Err(Error::UnknownType);
        }
        let data = bmp.data();
        let tex = unsafe {
            let mut t = 0u32;
            glGenTextures(1, &mut t);
            glBindTexture(GL_TEXTURE_2D, t);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexImage2D(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as i32,
                w as i32,
                h as i32,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                data.as_ptr() as *const c_void,
            );
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as i32);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as i32);
            t
        };
        Ok(BitmapHandle(Arc::new(GlesBitmap {
            tex,
            width: w,
            height: h,
        })))
    }

    fn update_texture(
        &mut self,
        handle: &BitmapHandle,
        bitmap: Bitmap<'_>,
        region: PixelRegion,
    ) -> Result<(), Error> {
        self.make_current();
        let Some(gb) = (handle.0.as_ref() as &dyn Any).downcast_ref::<GlesBitmap>() else {
            return Err(Error::UnknownHandle(handle.clone()));
        };
        let bmp = bitmap.to_rgba();
        let src_w = bmp.width();
        let rw = region.x_max.saturating_sub(region.x_min);
        let rh = region.y_max.saturating_sub(region.y_min);
        if rw == 0 || rh == 0 {
            return Ok(());
        }
        let data = bmp.data();
        let mut rows = Vec::with_capacity((rw * rh * 4) as usize);
        for y in 0..rh {
            let src_off = (((region.y_min + y) as usize) * src_w as usize
                + region.x_min as usize)
                * 4;
            let row_len = rw as usize * 4;
            if src_off + row_len <= data.len() {
                rows.extend_from_slice(&data[src_off..src_off + row_len]);
            } else {
                rows.resize(rows.len() + row_len, 0);
            }
        }
        unsafe {
            glBindTexture(GL_TEXTURE_2D, gb.tex);
            glTexSubImage2D(
                GL_TEXTURE_2D,
                0,
                region.x_min as i32,
                region.y_min as i32,
                rw as i32,
                rh as i32,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                rows.as_ptr() as *const c_void,
            );
        }
        Ok(())
    }

    fn create_context3d(
        &mut self,
        _profile: Context3DProfile,
    ) -> Result<Box<dyn ruffle_render::backend::Context3D>, Error> {
        Err(Error::Unimplemented(Cow::Borrowed("Context3D (Stage3D)")))
    }

    fn debug_info(&self) -> Cow<'static, str> {
        self.debug_info.clone()
    }

    fn name(&self) -> &'static str {
        "gles-ios"
    }

    fn set_quality(&mut self, _quality: StageQuality) {}

    fn compile_pixelbender_shader(
        &mut self,
        _shader: PixelBenderShader,
    ) -> Result<PixelBenderShaderHandle, Error> {
        Err(Error::Unimplemented(Cow::Borrowed("PixelBender")))
    }

    fn run_pixelbender_shader(
        &mut self,
        _handle: PixelBenderShaderHandle,
        _arguments: &[PixelBenderShaderArgument],
        _target: &PixelBenderTarget,
    ) -> Result<PixelBenderOutput, Error> {
        Err(Error::Unimplemented(Cow::Borrowed("PixelBender")))
    }

    fn resolve_sync_handle(
        &mut self,
        _handle: Box<dyn SyncHandle>,
        _with_rgba: RgbaBufRead,
    ) -> Result<(), Error> {
        Err(Error::Unimplemented(Cow::Borrowed("resolve_sync_handle")))
    }
}
