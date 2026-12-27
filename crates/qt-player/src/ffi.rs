//! The part of libmpv's C interface used here, looked up by name in the library.
use crate::{Error, Result};
use qt_common::dirs;
use std::ffi::{c_char, c_int, c_ulong, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

pub type Handle = *mut c_void;

#[repr(C)]
pub struct Event {
    pub id: c_int,
    pub error: c_int,
    pub reply: u64,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct Property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct EndFile {
    pub reason: c_int,
    pub error: c_int,
}
#[repr(C)]
pub struct Param {
    pub kind: c_int,
    pub data: *mut c_void,
}
#[repr(C)]
pub struct GlInit {
    pub get: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub ctx: *mut c_void,
}
#[repr(C)]
pub struct Fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub format: c_int,
}

pub mod event {
    pub const NONE: i32 = 0;
    pub const SHUTDOWN: i32 = 1;
    pub const COMMAND_REPLY: i32 = 5;
    pub const START_FILE: i32 = 6;
    pub const END_FILE: i32 = 7;
    pub const FILE_LOADED: i32 = 8;
    pub const VIDEO_RECONFIG: i32 = 17;
    pub const PLAYBACK_RESTART: i32 = 21;
    pub const PROPERTY: i32 = 22;
}
pub mod format {
    pub const STRING: i32 = 1;
    pub const FLAG: i32 = 3;
    pub const DOUBLE: i32 = 5;
}

macro_rules! api {
    ($($name:ident : fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        pub struct Lib { $(pub $name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* _lib: libloading::Library }
        impl Lib {
            fn load(l: libloading::Library) -> std::result::Result<Self, libloading::Error> {
                // SAFETY: the signatures are those of mpv/client.h and mpv/render.h for client API 2, which is checked
                // before use; the pointers stay valid because the library is kept in the same struct and never closed.
                unsafe { Ok(Self { $($name: *l.get(concat!("mpv_", stringify!($name)).as_bytes())?,)* _lib: l }) }
            }
        }
    };
}
api! {
    client_api_version: fn() -> c_ulong;
    create: fn() -> Handle;
    initialize: fn(Handle) -> c_int;
    terminate_destroy: fn(Handle);
    set_option_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    get_property_string: fn(Handle, *const c_char) -> *mut c_char;
    observe_property: fn(Handle, u64, *const c_char, c_int) -> c_int;
    command_async: fn(Handle, u64, *const *const c_char) -> c_int;
    wait_event: fn(Handle, f64) -> *mut Event;
    error_string: fn(c_int) -> *const c_char;
    free: fn(*mut c_void);
    render_context_create: fn(*mut Handle, Handle, *mut Param) -> c_int;
    render_context_set_update_callback: fn(Handle, Option<extern "C" fn(*mut c_void)>, *mut c_void);
    render_context_update: fn(Handle) -> u64;
    render_context_render: fn(Handle, *mut Param) -> c_int;
    render_context_report_swap: fn(Handle);
    render_context_free: fn(Handle);
}

#[cfg(windows)]
const NAMES: [&str; 3] = ["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"];
#[cfg(target_os = "macos")]
const NAMES: [&str; 2] = ["libmpv.2.dylib", "libmpv.dylib"];
#[cfg(all(unix, not(target_os = "macos")))]
const NAMES: [&str; 2] = ["libmpv.so.2", "libmpv.so"];

/// The library, once found. Looked for beside the app, in the app's own tools folder, then where the system keeps it.
pub fn lib() -> Result<&'static Lib> {
    static LIB: OnceLock<Lib> = OnceLock::new();
    if let Some(l) = LIB.get() {
        return Ok(l);
    }
    // How the app does without a player, tried on a computer that has one.
    #[cfg(debug_assertions)]
    if std::env::var_os("QT_NO_PLAYER").is_some() {
        return Err(Error::Broken("switched off for a test".into()));
    }
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf()));
    let folders = beside.iter().flat_map(|d| [d.clone(), d.join("lib"), d.join("../Frameworks")]).chain([dirs::bin()]);
    let own = folders.flat_map(|d| NAMES.map(|n| d.join(n))).filter(|p| p.exists());
    let mut why = Error::Missing;
    for path in own.chain(NAMES.map(PathBuf::from)) {
        // SAFETY: loading runs the library's start-up code; only libmpv's own file names in the app's and the system's
        // folders are tried.
        let l = match unsafe { libloading::Library::new(&path) }.and_then(Lib::load) {
            Ok(l) => l,
            Err(e) => {
                // There but unusable: something it needs is missing, or the file is damaged.
                if path.is_absolute() && matches!(why, Error::Missing) {
                    let cause = std::error::Error::source(&e).map(|s| s.to_string());
                    why = Error::Broken(cause.unwrap_or_else(|| "it isn't the right kind of file".into()));
                }
                continue;
            }
        };
        // SAFETY: takes nothing and only returns a number.
        if unsafe { (l.client_api_version)() } >> 16 == 2 {
            return Ok(LIB.get_or_init(|| l));
        }
    }
    Err(why)
}
