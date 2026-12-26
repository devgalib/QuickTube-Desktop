//! The picture, drawn by the graphics card into a texture the app's window shows under its own controls.
use crate::ffi::{Fbo, GlInit, Handle, Param};
use crate::mpv::{Core, Mpv};
use crate::{Error, Result};
use glow::HasContext;
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;

type Loader<'a> = &'a dyn Fn(&CStr) -> *const c_void;

thread_local! {
    /// The window's function finder, only while a call into mpv runs that may use it.
    static LOADER: Cell<Option<*const Loader<'static>>> = const { Cell::new(None) };
}

extern "C" fn find(_: *mut c_void, name: *const c_char) -> *mut c_void {
    let Some(p) = LOADER.get().filter(|_| !name.is_null()) else { return std::ptr::null_mut() };
    // SAFETY: `with_loader` put the pointer there and is still running, since it only calls into mpv, which calls this on
    // the same thread. `name` is a C string from mpv.
    unsafe { (*p)(CStr::from_ptr(name)).cast_mut() }
}

fn with_loader<R>(l: Loader<'_>, f: impl FnOnce() -> R) -> R {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            LOADER.set(None);
        }
    }
    let p: *const Loader<'_> = &l;
    LOADER.set(Some(p.cast()));
    let _clear = Clear;
    f()
}

/// The connection a Linux desktop gave the window; it must outlive the `Renderer`.
#[derive(Clone, Copy)]
pub enum Display {
    X11(*mut c_void),
    Wayland(*mut c_void),
    Other,
}

struct Target {
    texture: glow::Texture,
    buffer: glow::Framebuffer,
    size: (u32, u32),
}

/// Belongs to the window's drawing thread; make, use and drop it while the window's graphics context is current.
pub struct Renderer {
    core: Arc<Core>,
    ctx: Handle,
    gl: glow::Context,
    target: Option<Target>,
    /// Kept alive for the callback.
    _wake: Box<Box<dyn Fn() + Send + Sync>>,
}

extern "C" fn woken(p: *mut c_void) {
    // SAFETY: points to the box in `Renderer`, which removes the callback before it goes away.
    let f = unsafe { &*p.cast::<Box<dyn Fn() + Send + Sync>>() };
    f();
}

impl Renderer {
    /// `wake` is called, on any thread, when a new picture waits.
    /// `display`: the window's connection to the desktop, so pictures decoded by the graphics chip can stay on it.
    pub fn new(
        player: &Mpv,
        loader: Loader<'_>,
        display: Display,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let core = player.core.clone();
        // SAFETY: the caller's loader finds the current context's functions.
        let gl = unsafe { glow::Context::from_loader_function_cstr(|n| loader(n)) };
        let mut init = GlInit { get: find, ctx: std::ptr::null_mut() };
        let (kind, data) = match display {
            Display::X11(p) if !p.is_null() => (8, p),
            Display::Wayland(p) if !p.is_null() => (9, p),
            _ => (0, std::ptr::null_mut()),
        };
        let mut params = [
            Param { kind: 1, data: c"opengl".as_ptr().cast_mut().cast() },
            Param { kind: 2, data: (&raw mut init).cast() },
            Param { kind, data },
            Param { kind: 0, data: std::ptr::null_mut() },
        ];
        let mut ctx: Handle = std::ptr::null_mut();
        // SAFETY: parameters as render.h asks (type, GL init, end), alive during the call.
        let e = with_loader(loader, || unsafe {
            (core.lib.render_context_create)(&mut ctx, core.handle, params.as_mut_ptr())
        });
        if e < 0 || ctx.is_null() {
            return Err(Error::Start("no picture on this graphics driver".into()));
        }
        let wake: Box<Box<dyn Fn() + Send + Sync>> = Box::new(Box::new(wake));
        let p: *const Box<dyn Fn() + Send + Sync> = &*wake;
        // SAFETY: the box outlives the callback, see Drop.
        unsafe { (core.lib.render_context_set_update_callback)(ctx, Some(woken), p.cast_mut().cast()) };
        Ok(Self { core, ctx, gl, target: None, _wake: wake })
    }

    /// Draws the newest picture when there is one, or when the size changed. The texture's number,
    /// whether it is a new one and whether it holds a new picture.
    pub fn draw(&mut self, loader: Loader<'_>, w: u32, h: u32) -> Option<(std::num::NonZeroU32, bool, bool)> {
        let (w, h) = (w.clamp(1, 7680), h.clamp(1, 4320));
        // SAFETY: a live render context on its own thread.
        let fresh = unsafe { (self.core.lib.render_context_update)(self.ctx) } & 1 != 0;
        let resized = self.target.as_ref().is_none_or(|t| t.size != (w, h));
        if resized {
            self.drop_target();
            self.target = Some(self.make(w, h)?);
        }
        let t = self.target.as_ref()?;
        if fresh || resized {
            let mut fbo = Fbo { fbo: t.buffer.0.get() as c_int, w: w as c_int, h: h as c_int, format: 0 };
            let (mut flip, mut wait): (c_int, c_int) = (0, 0);
            let mut params = [
                Param { kind: 3, data: (&raw mut fbo).cast() },
                Param { kind: 4, data: (&raw mut flip).cast() },
                Param { kind: 12, data: (&raw mut wait).cast() },
                Param { kind: 0, data: std::ptr::null_mut() },
            ];
            with_loader(loader, || {
                // SAFETY: parameters as render.h asks, alive during the call; the context is current (see the struct).
                unsafe {
                    (self.core.lib.render_context_render)(self.ctx, params.as_mut_ptr());
                    (self.core.lib.render_context_report_swap)(self.ctx);
                }
            });
            // SAFETY: gives the window back its own frame buffer.
            unsafe { self.gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
        }
        Some((t.texture.0, resized, fresh))
    }

    fn make(&self, w: u32, h: u32) -> Option<Target> {
        let gl = &self.gl;
        // SAFETY: plain texture and frame buffer set-up on the current context; nothing is read from memory.
        unsafe {
            let texture = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w as i32,
                h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let buffer = gl.create_framebuffer().ok()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            Some(Target { texture, buffer, size: (w, h) })
        }
    }
    fn drop_target(&mut self) {
        if let Some(t) = self.target.take() {
            // SAFETY: made by `make` on this context and used nowhere else.
            unsafe {
                self.gl.delete_framebuffer(t.buffer);
                self.gl.delete_texture(t.texture);
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the callback goes first, so nothing uses `_wake` after this; the context is freed once.
        unsafe {
            (self.core.lib.render_context_set_update_callback)(self.ctx, None, std::ptr::null_mut());
            (self.core.lib.render_context_free)(self.ctx);
        }
        self.drop_target();
    }
}

/// The texture as a picture for the window. Only valid in the frame it was drawn for.
#[cfg(feature = "slint")]
pub fn picture(texture: std::num::NonZeroU32, w: u32, h: u32) -> slint::Image {
    // SAFETY: called while the window draws, with a texture `Renderer::draw` just returned from the same context; the
    // window shows it only until the next draw, which gives it a new one before the old one is deleted.
    unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(texture, (w, h).into()).build() }
}
