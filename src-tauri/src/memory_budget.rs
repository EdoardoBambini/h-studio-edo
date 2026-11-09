//! Memory budgets for model admission and fitting, plus platform memory telemetry.

use crate::settings::{MemoryProtectionMode, Settings};
use sysinfo::System;

const MIB: u64 = 1024 * 1024;
/// Fit below the load budget: driver allocations and work buffers can grow
/// after a native estimate. This is headroom, never an increase in the limit.
pub(crate) fn operating_headroom(total: u64) -> u64 {
    (total / 50).clamp(64 * MIB, 512 * MIB).min(total / 8)
}

/// LM Studio's verified Balanced tracked-process budget: 75% of the first
/// 16 GiB, then 85% of additional RAM. Preserve the separate physical reserve.
pub(crate) fn automatic_ram_budget(total: u64, reserve: u64) -> u64 {
    preset_ram_budget(MemoryProtectionMode::Balanced, total, reserve)
}
fn preset_ram_budget(mode: MemoryProtectionMode, total: u64, reserve: u64) -> u64 {
    let (first_percent, remaining_percent) = match mode {
        MemoryProtectionMode::Strict => (65, 85),
        MemoryProtectionMode::Relaxed => (85, 90),
        _ => (75, 85),
    };
    let first = total.min(16 * 1024 * MIB);
    let remaining = total.saturating_sub(first);
    let layered = ((u128::from(first) * first_percent + u128::from(remaining) * remaining_percent)
        / 100) as u64;
    layered.min(total.saturating_sub(reserve))
}

fn preset_vram_reserve(mode: MemoryProtectionMode, total: u64, custom: u64) -> u64 {
    match mode {
        MemoryProtectionMode::Relaxed | MemoryProtectionMode::Off => 0,
        MemoryProtectionMode::Strict => (2 * 1024 * MIB).min(total / 4),
        MemoryProtectionMode::Custom if custom != 0 => custom,
        _ => (1024 * MIB).min(total / 4),
    }
}
pub(crate) fn fit_vram_budget(settings: &Settings, total: u64) -> Option<(u64, u64)> {
    if !settings.memory_protection_enabled() {
        return None;
    }
    let [_, _, custom_reserve, custom_limit] = settings.custom_memory_parameters();
    Some(vram_budget(
        settings.memory_protection_mode,
        total,
        u64::from(custom_reserve) * MIB,
        u64::from(custom_limit) * MIB,
    ))
}
fn vram_budget(
    mode: MemoryProtectionMode,
    total: u64,
    custom_reserve: u64,
    custom_limit: u64,
) -> (u64, u64) {
    let reserve = preset_vram_reserve(mode, total, custom_reserve);
    let maximum = total.saturating_sub(reserve);
    let limit = if mode == MemoryProtectionMode::Custom && custom_limit != 0 {
        maximum.min(custom_limit)
    } else {
        maximum
    };
    (reserve, limit)
}

pub(super) fn fit_ram_budget(settings: &Settings, total: u64) -> Option<(u64, u64)> {
    let budget = RamBudget::resolve(settings, total)?;
    Some((budget.reserve, budget.limit))
}

/// Fresh, read-only admission headroom, including applications and resident peers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdmissionRamBudget {
    pub(crate) process_limit_mib: u64,
    pub(crate) available_after_reserve_mib: u64,
    pub(crate) physical_total_mib: u64,
}

fn admission_ram_budget_from_capacity(
    settings: &Settings,
    total: u64,
    available: u64,
) -> Option<AdmissionRamBudget> {
    let (reserve, limit) = fit_ram_budget(settings, total)?;
    Some(AdmissionRamBudget {
        process_limit_mib: limit / MIB,
        available_after_reserve_mib: available.min(total).saturating_sub(reserve) / MIB,
        physical_total_mib: total / MIB,
    })
}

pub(crate) fn admission_ram_budget(settings: &Settings) -> Option<AdmissionRamBudget> {
    let mut system = System::new();
    system.refresh_memory();
    admission_ram_budget_from_capacity(settings, system.total_memory(), available_memory(&system))
}

/// Validate the configured reserve against capacity, independently of current usage.
pub(crate) fn validate_ram_reserve(settings: &Settings) -> Result<(), String> {
    let [reserve, _, _, _] = settings.custom_memory_parameters();
    if reserve == 0 {
        return Ok(());
    }
    let mut system = System::new();
    system.refresh_memory();
    let total = system.total_memory();
    if total > 0 && total.saturating_sub(u64::from(reserve) * MIB) < 256 * MIB {
        return Err("The system memory reserve must leave at least 256 MiB for the provider.".into());
    }
    Ok(())
}

struct RamBudget {
    reserve: u64,
    limit: u64,
}

impl RamBudget {
    fn resolve(settings: &Settings, total: u64) -> Option<Self> {
        if !settings.memory_protection_enabled() || total < 512 * MIB {
            return None;
        }
        let [custom_reserve, custom_limit, _, _] = settings.custom_memory_parameters();
        let reserve = match settings.memory_protection_mode {
            MemoryProtectionMode::Relaxed => 0,
            MemoryProtectionMode::Balanced => (2 * 1024 * MIB).min(total / 4),
            MemoryProtectionMode::Strict => (4 * 1024 * MIB).min(total / 4),
            _ if custom_reserve == 0 => {
                // At least 2 GiB on normal desktops, 10% on large-memory hosts;
                // never reserve over a quarter of RAM on small machines.
                (2 * 1024 * MIB).max(total / 10).min(total / 4)
            }
            _ => u64::from(custom_reserve) * MIB,
        };
        let maximum = total.checked_sub(reserve).filter(|n| *n >= 256 * MIB)?;
        let limit = if custom_limit == 0 {
            if settings.memory_protection_mode == MemoryProtectionMode::Custom {
                automatic_ram_budget(total, reserve)
            } else {
                preset_ram_budget(settings.memory_protection_mode, total, reserve)
            }
        } else {
            maximum.min(u64::from(custom_limit) * MIB)
        };
        Some(Self { reserve, limit })
    }
}

#[cfg(target_os = "linux")]
fn proportional_resident_memory(pid: u32) -> Option<u64> {
    // PSS apportions shared resident pages between their actual processes,
    // including gguf mmap pages. Reading only owned process rollups also avoids
    // collecting paths or memory maps belonging to unrelated applications.
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    parse_proportional_memory(&rollup)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proportional_memory(rollup: &str) -> Option<u64> {
    let line = rollup.lines().find_map(|line| line.strip_prefix("Pss:"))?;
    let mut columns = line.split_whitespace();
    let kib: u64 = columns.next()?.parse().ok()?;
    if columns.next()? != "kB" {
        return None;
    }
    kib.checked_mul(1024)
}

#[cfg(target_os = "macos")]
fn physical_footprint(pid: u32) -> Option<u64> {
    // Activity Monitor's physical footprint includes memory charged to the
    // process by Metal without counting all shared resident mappings in full.
    // Same-user process usage is readable without an administrator prompt.
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            i32::try_from(pid).ok()?,
            libc::RUSAGE_INFO_V2,
            &mut usage as *mut _ as *mut libc::rusage_info_t,
        )
    };
    (result == 0).then_some(usage.ri_phys_footprint)
}

/// Attribution for resource charts. Summed RSS would count shared pages more
/// than once.
pub(crate) fn attributed_process_memory(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        proportional_resident_memory(pid)
    }
    #[cfg(target_os = "macos")]
    {
        physical_footprint(pid)
    }
    #[cfg(target_os = "windows")]
    {
        private_working_set(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = pid;
        None
    }
}

#[cfg(target_os = "windows")]
fn private_working_set(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    // EX2 exposes private resident bytes, unlike PrivateUsage (committed virtual
    // memory). Older Windows versions can reject this counter: unknown remains
    // unknown and the chart then shows the overall total only.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        counters.PrivateWorkingSetSize = usize::MAX;
        let read = K32GetProcessMemoryInfo(
            process,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            counters.cb,
        );
        CloseHandle(process);
        (read != 0 && counters.PrivateWorkingSetSize <= counters.WorkingSetSize)
            .then_some(counters.PrivateWorkingSetSize as u64)
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn available_memory(system: &System) -> u64 {
    system.available_memory()
}

#[cfg(target_os = "macos")]
pub(crate) fn available_memory(_system: &System) -> u64 {
    // sysinfo 0.33 subtracts compressed pages from free+inactive again, which
    // can report zero available bytes on a usable Mac. Read the actual Mach
    // page counters, excluding the already-occupied compressor from this sum.
    // Purgeable pages overlap active/inactive accounting, so avoid double count.
    // These stable libSystem APIs are declared here because libc's Mach subset
    // omits mach_port_deallocate. Release the send right on every sample.
    unsafe extern "C" {
        fn mach_host_self() -> libc::mach_port_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            port: libc::mach_port_t,
        ) -> libc::kern_return_t;
        static mach_task_self_: libc::mach_port_t;
    }
    unsafe {
        let host = mach_host_self();
        let mut stat: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let result = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            &mut stat as *mut _ as *mut libc::integer_t,
            &mut count,
        );
        mach_port_deallocate(mach_task_self_, host);
        if result != libc::KERN_SUCCESS {
            return 0;
        }
        let page_size = libc::sysconf(libc::_SC_PAGESIZE);
        if page_size <= 0 {
            return 0;
        }
        u64::from(stat.free_count)
            .saturating_add(u64::from(stat.inactive_count))
            .saturating_mul(page_size as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operating_headroom_is_bounded_and_never_more_than_an_eighth_of_capacity() {
        assert_eq!(operating_headroom(24 * 1024 * MIB), 24 * 1024 * MIB / 50);
        assert_eq!(operating_headroom(64 * 1024 * MIB), 512 * MIB);
        assert_eq!(operating_headroom(256 * MIB), 32 * MIB);
    }

    #[test]
    fn admission_budget_measures_headroom_without_replacing_manual_or_disabled_policy() {
        let total = 16 * 1024 * MIB;
        let settings = Settings::default();
        assert_eq!(
            admission_ram_budget_from_capacity(&settings, total, 8 * 1024 * MIB),
            Some(AdmissionRamBudget {
                process_limit_mib: 12 * 1024,
                available_after_reserve_mib: 6 * 1024,
                physical_total_mib: 16 * 1024
            })
        );
        assert_eq!(
            admission_ram_budget_from_capacity(&settings, total, 1024 * MIB)
                .unwrap()
                .available_after_reserve_mib,
            0
        );
        let manual = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom,
            runner_memory_limit_mib: 4096,
            ..settings.clone()
        };
        assert_eq!(
            admission_ram_budget_from_capacity(&manual, total, 8 * 1024 * MIB)
                .unwrap()
                .process_limit_mib,
            4096
        );
        let disabled = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Off,
            ..settings
        };
        assert_eq!(
            admission_ram_budget_from_capacity(&disabled, total, 8 * 1024 * MIB),
            None
        );
    }

    #[test]
    fn automatic_and_manual_budgets_preserve_physical_headroom() {
        let settings = Settings::default();
        let small = RamBudget::resolve(&settings, 4 * 1024 * MIB).unwrap();
        assert_eq!(small.reserve, 1024 * MIB);
        assert_eq!(small.limit, 3 * 1024 * MIB);
        let normal = RamBudget::resolve(&settings, 16 * 1024 * MIB).unwrap();
        assert_eq!(normal.reserve, 2 * 1024 * MIB);
        assert_eq!(normal.limit, 12 * 1024 * MIB);
        let large = RamBudget::resolve(&settings, 64 * 1024 * MIB).unwrap();
        assert_eq!(large.reserve, 2 * 1024 * MIB);
        assert_eq!(
            large.limit,
            (12 * 1024 * MIB) + (48 * 1024 * MIB * 85 / 100)
        );
        let manual = Settings {
            memory_protection_mode: crate::settings::MemoryProtectionMode::Custom,
            memory_reserve_mib: 4096,
            runner_memory_limit_mib: 60 * 1024,
            ..settings
        };
        let budget = RamBudget::resolve(&manual, 16 * 1024 * MIB).unwrap();
        assert_eq!(budget.reserve, 4096 * MIB);
        assert_eq!(budget.limit, 12 * 1024 * MIB);
        assert!(RamBudget::resolve(&manual, 4 * 1024 * MIB).is_none());
    }

    #[test]
    fn layered_auto_budget_clamps_to_reserve_and_preserves_manual_limits() {
        let total = 16 * 1024 * MIB;
        assert_eq!(automatic_ram_budget(total, 6 * 1024 * MIB), 10 * 1024 * MIB);
        assert_eq!(
            automatic_ram_budget(u64::MAX, 0),
            ((u128::from(16 * 1024 * MIB) * 75 + u128::from(u64::MAX - 16 * 1024 * MIB) * 85) / 100)
                as u64
        );
        let manual = RamBudget::resolve(
            &Settings {
                memory_protection_mode: crate::settings::MemoryProtectionMode::Custom,
                runner_memory_limit_mib: 14 * 1024,
                ..Default::default()
            },
            total,
        )
        .unwrap();
        assert_eq!(manual.limit, 14 * 1024 * MIB);
    }

    #[test]
    fn presets_use_verified_layered_ram_budgets_and_explicit_zero_margins() {
        for total in [512 * MIB, 4 * 1024 * MIB, 16 * 1024 * MIB, 64 * 1024 * MIB] {
            let strict = RamBudget::resolve(
                &Settings {
                    memory_protection_mode: MemoryProtectionMode::Strict,
                    ..Default::default()
                },
                total,
            )
            .unwrap();
            let balanced = RamBudget::resolve(&Settings::default(), total).unwrap();
            let relaxed = RamBudget::resolve(
                &Settings {
                    memory_protection_mode: MemoryProtectionMode::Relaxed,
                    ..Default::default()
                },
                total,
            )
            .unwrap();
            assert_eq!(strict.reserve, (4 * 1024 * MIB).min(total / 4));
            assert_eq!(balanced.reserve, (2 * 1024 * MIB).min(total / 4));
            assert_eq!(relaxed.reserve, 0);
            assert!(strict.limit <= balanced.limit && balanced.limit <= relaxed.limit);
            assert!(strict.limit <= total - strict.reserve);
            let first = total.min(16 * 1024 * MIB);
            let remainder = total - first;
            assert_eq!(
                relaxed.limit,
                ((u128::from(first) * 85 + u128::from(remainder) * 90) / 100) as u64
            );
        }
        let total = 24 * 1024 * MIB;
        for (mode, reserve) in [
            (MemoryProtectionMode::Strict, 2048 * MIB),
            (MemoryProtectionMode::Balanced, 1024 * MIB),
            (MemoryProtectionMode::Relaxed, 0),
        ] {
            assert_eq!(
                fit_vram_budget(
                    &Settings {
                        memory_protection_mode: mode,
                        ..Default::default()
                    },
                    total
                ),
                Some((reserve, total - reserve))
            );
        }
        let relaxed = Settings {
            memory_protection_mode: MemoryProtectionMode::Relaxed,
            ..Default::default()
        };
        assert_eq!(relaxed.memory_gpu_fit_margin_mib(), 0);
        assert_eq!(fit_vram_budget(&relaxed, 512 * MIB), Some((0, 512 * MIB)));
        assert_eq!(
            fit_vram_budget(
                &Settings {
                    memory_protection_mode: MemoryProtectionMode::Off,
                    ..Default::default()
                },
                total
            ),
            None
        );
    }

    #[test]
    fn presets_ignore_hidden_custom_values_without_erasing_them() {
        let mut settings = Settings {
            memory_reserve_mib: 1_048_576,
            runner_memory_limit_mib: 256,
            vram_reserve_mib: 1_048_576,
            runner_vram_limit_mib: 256,
            ..Default::default()
        };
        let total = 64 * 1024 * MIB;
        let policy = RamBudget::resolve(&settings, total).unwrap();
        let default = RamBudget::resolve(&Settings::default(), total).unwrap();
        assert_eq!(policy.reserve, default.reserve);
        assert_eq!(policy.limit, default.limit);
        assert_eq!(
            fit_vram_budget(&settings, total),
            fit_vram_budget(&Settings::default(), total)
        );
        assert_eq!(
            settings.memory_policy_key(),
            Settings::default().memory_policy_key()
        );
        assert_eq!(settings.vram_reserve_mib, 1_048_576);
        settings.memory_protection_mode = MemoryProtectionMode::Custom;
        assert!(RamBudget::resolve(&settings, total).is_none());
        let custom_auto = RamBudget::resolve(
            &Settings {
                memory_protection_mode: MemoryProtectionMode::Custom,
                ..Default::default()
            },
            total,
        )
        .unwrap();
        assert_eq!(custom_auto.reserve, total / 10);
        assert!(custom_auto.reserve > default.reserve);
    }

    #[test]
    fn proportional_memory_counts_only_the_pss_counter_once() {
        let sample = "Rss: 1048576 kB\nPss: 524288 kB\nPss_Anon: 131072 kB\nPss_File: 393216 kB\n";
        assert_eq!(parse_proportional_memory(sample), Some(512 * MIB));
        assert_eq!(parse_proportional_memory("Rss: 100 kB\n"), None);
        assert_eq!(parse_proportional_memory("Pss: 50 MB\n"), None);
        assert_eq!(
            parse_proportional_memory("Pss: 18446744073709551615 kB\n"),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_can_read_its_actual_physical_footprint_without_privileges() {
        assert!(physical_footprint(std::process::id()).is_some_and(|bytes| bytes > 0));
        assert_eq!(physical_footprint(u32::MAX), None);
    }
}
