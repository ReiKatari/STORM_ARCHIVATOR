use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceProfile {
    Turbo,
    Balanced,
    Eco,
    Custom,
}

impl Default for ResourceProfile {
    fn default() -> Self {
        Self::Balanced
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerConfig {
    pub profile: ResourceProfile,
    pub threads: usize,
    pub ram_limit_mb: usize,
    pub low_priority: bool,
    pub background_io: bool,
}

impl SchedulerConfig {
    pub fn from_profile(profile: ResourceProfile, custom_threads: usize, custom_ram_mb: usize) -> Self {
        let logical = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let physical = (logical / 2).max(2);

        match profile {
            ResourceProfile::Turbo => Self {
                profile,
                threads: logical,
                ram_limit_mb: 512,
                low_priority: false,
                background_io: false,
            },
            ResourceProfile::Balanced => Self {
                profile,
                threads: physical.max(logical.saturating_sub(2)).min(logical).max(2),
                ram_limit_mb: 256,
                low_priority: true,
                background_io: false,
            },
            ResourceProfile::Eco => Self {
                profile,
                threads: (logical / 4).max(1),
                ram_limit_mb: 64,
                low_priority: true,
                background_io: true,
            },
            ResourceProfile::Custom => Self {
                profile,
                threads: custom_threads.clamp(1, logical.max(1)),
                ram_limit_mb: custom_ram_mb.clamp(32, 2048),
                low_priority: custom_threads < logical,
                background_io: false,
            },
        }
    }

    pub fn build_pool(&self) -> anyhow::Result<ThreadPool> {
        let low = self.low_priority;
        let bg_io = self.background_io;
        let pool = ThreadPoolBuilder::new()
            .num_threads(self.threads.max(1))
            .thread_name(|i| format!("storm-arc-{i}"))
            .start_handler(move |_| {
                apply_thread_priority(low, bg_io);
            })
            .build()?;
        Ok(pool)
    }
}

#[cfg(target_os = "windows")]
pub fn apply_thread_priority(low: bool, background_io: bool) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
    };
    unsafe {
        let th = GetCurrentThread();
        if background_io {
            let _ = SetThreadPriority(th, THREAD_MODE_BACKGROUND_BEGIN as i32);
        } else if low {
            let _ = SetThreadPriority(th, THREAD_PRIORITY_BELOW_NORMAL);
        } else {
            let _ = SetThreadPriority(th, THREAD_PRIORITY_NORMAL);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply_thread_priority(_low: bool, _background_io: bool) {}
