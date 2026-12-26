//! glibc keeps freed memory in up to eight pools for each processor core, and video and pictures leave them full of holes.
//! It lives in this crate because only here is `unsafe` allowed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc {
    use std::ffi::c_int;
    unsafe extern "C" {
        pub fn mallopt(what: c_int, value: c_int) -> c_int;
        pub fn malloc_trim(keep: usize) -> c_int;
    }
    pub const M_ARENA_MAX: c_int = -8;
}

/// Two pools are enough. For the start of the program, before other threads ask for memory.
pub fn few_pools() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: a documented call with plain numbers; an unknown value is refused by the return code.
    unsafe {
        glibc::mallopt(glibc::M_ARENA_MAX, 2);
    }
}

/// Gives unused memory back to the system. Takes a few milliseconds: not for the thread that draws.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: a documented call that any thread may make at any time.
    unsafe {
        glibc::malloc_trim(0);
    }
}
