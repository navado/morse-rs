//! Ctrl-C while streaming: the first SIGINT asks the read loop to stop, so
//! the decoder is flushed and the final text printed (in a pipeline the
//! upstream program usually exits on the same signal, which ends the input
//! anyway); a second SIGINT ends the process at once.

#[cfg(unix)]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};

    static HIT: AtomicBool = AtomicBool::new(false);
    const SIGINT: i32 = 2; // the same on Linux, macOS and the BSDs
    const SIG_DFL: usize = 0;

    extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }

    extern "C" fn on_sigint(_: i32) {
        HIT.store(true, Ordering::SeqCst);
        // async-signal-safe: the next Ctrl-C terminates
        // SAFETY: restores the default disposition of SIGINT.
        unsafe {
            signal(SIGINT, SIG_DFL);
        }
    }

    pub fn install() {
        let h: extern "C" fn(i32) = on_sigint;
        // SAFETY: the handler only stores an atomic and calls signal().
        unsafe {
            signal(SIGINT, h as usize);
        }
    }

    pub fn hit() -> bool {
        HIT.load(Ordering::SeqCst)
    }
}

#[cfg(not(unix))]
mod imp {
    pub fn install() {}

    pub fn hit() -> bool {
        false
    }
}

pub use imp::{hit, install};
