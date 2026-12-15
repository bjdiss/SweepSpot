//! Worker-count budgeting and OS thread-priority hints for background acoustic simulations.
//!
//! Leaving at least 1–2 logical cores unsubscribed and lowering worker priority on Windows keeps
//! the UI event loop, audio engine, and native OS shell/file dialogs responsive even while a
//! heavy heatmap and 3D ray-tracing simulation run concurrently.

/// Worker count for a parallel simulation loop with `max_work` independent chunks.
///
/// Reserves headroom for UI, audio, and OS shell threads instead of saturating 100% of logical CPUs.
pub fn sim_worker_count(max_work: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    sim_worker_count_for(cores, max_work)
}

fn sim_worker_count_for(cores: usize, max_work: usize) -> usize {
    let budget = match cores {
        0..=2 => 1,
        3..=6 => cores - 1,
        _ => cores - 2,
    };
    budget.min(max_work.max(1)).max(1)
}

/// Lower the current OS thread's scheduling priority so background compute never starves
/// interactive UI or OS file-dialog shell workers.
#[cfg(windows)]
pub fn lower_current_thread_priority() {
    type Handle = isize;
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> Handle;
        fn SetThreadPriority(thread: Handle, priority: i32) -> i32;
    }
    // SAFETY: GetCurrentThread returns a pseudo-handle valid for the calling thread;
    // SetThreadPriority with THREAD_PRIORITY_BELOW_NORMAL is a benign scheduling hint.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// No-op on non-Windows platforms (POSIX `nice` is process-wide and would affect audio threads).
#[cfg(not(windows))]
pub fn lower_current_thread_priority() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sim_worker_count_leaves_headroom_and_respects_max_work() {
        assert_eq!(sim_worker_count_for(1, 100), 1);
        assert_eq!(sim_worker_count_for(2, 100), 1);
        assert_eq!(sim_worker_count_for(4, 100), 3);
        assert_eq!(sim_worker_count_for(8, 100), 6);
        assert_eq!(sim_worker_count_for(16, 100), 14);
        assert_eq!(sim_worker_count_for(16, 3), 3);
        assert_eq!(sim_worker_count_for(8, 0), 1);
    }
}
