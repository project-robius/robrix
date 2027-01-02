// this stub is necessary because some platforms require building
// as dll (mobile / wasm) and some require to be built as executable
// unfortunately cargo doesn't facilitate this without a main.rs stub

// Hide the command prompt console window on Windows, if desired.
// TODO: move this into Makepad itself as an addition to the `MAKEPAD` env var.
#![cfg_attr(
    all(any(feature = "hide_windows_console", packaging_build), target_os = "windows"),
    windows_subsystem = "windows",
)]

fn main() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    give_back_freed_memory();

    robrix::app::app_main()
}

/// Makes glibc give freed memory back to the system right away, instead of holding on to it.
///
/// It only gives back memory above certain sizes, and it raises those up to 32 and 64 MB
/// whenever a larger buffer is freed, e.g., a decoded image. So after viewing some GIFs,
/// Robrix kept hundreds of megabytes that nothing used anymore.
/// Once we set one of those sizes, glibc no longer raises them.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back_freed_memory() {
    const MIN_LARGE_BUFFER_BYTES: libc::c_int = 256 * 1024;
    // SAFETY: this only changes a setting, and no other thread is running yet.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, MIN_LARGE_BUFFER_BYTES);
    }
}
