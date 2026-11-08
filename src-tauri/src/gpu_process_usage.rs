//! Process attribution is separate from adapter-wide counters used for memory
//! protection. Missing driver accounting must not turn into a measured zero.
use super::GpuMemorySnapshot;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct ProcessGpuUsage {
    pub memory_bytes: Option<u64>,
    pub utilization_percent: Option<f64>,
    pub memory_accounting: Option<&'static str>,
}

#[derive(Default)]
pub struct ProcessSampler {
    #[cfg(target_os = "linux")]
    linux: linux::Sampler,
}

impl ProcessSampler {
    pub fn sample(
        &mut self,
        identities: &HashMap<u32, u64>,
        gpus: &[GpuMemorySnapshot],
    ) -> HashMap<String, ProcessGpuUsage> {
        #[cfg(target_os = "linux")]
        {
            self.linux.sample(identities, gpus)
        }
        #[cfg(windows)]
        {
            let _ = gpus;
            super::platform::sample_process_usage(&identities.keys().copied().collect())
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            // Metal's currentAllocatedSize belongs to the calling process and
            // is not an adapter-wide or cross-process physical-memory counter.
            // Unified memory already has footprint attribution in the RAM bar.
            let _ = (identities, gpus);
            HashMap::new()
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux {
    use super::*;
    use crate::gpu_memory::MemoryKind;
    use std::{
        collections::HashSet,
        fs,
        io::ErrorKind,
        path::Path,
        time::{Duration, Instant},
    };

    #[derive(Clone, Debug, Default)]
    struct Client {
        device: String,
        id: String,
        resident: Option<u64>,
        shared: Option<u64>,
        engines: HashMap<String, u64>,
        capacities: HashMap<String, u64>,
        invalid_engines: bool,
    }

    fn quantity(value: &str, units: &[(&str, u64)]) -> Option<u64> {
        let mut words = value.split_whitespace();
        let count = words.next()?.parse::<u64>().ok()?;
        let unit = words.next().unwrap_or("");
        if words.next().is_some() {
            return None;
        }
        let multiplier = units.iter().find(|(name, _)| *name == unit)?.1;
        count.checked_mul(multiplier)
    }

    fn memory(value: &str) -> Option<u64> {
        quantity(
            value,
            &[
                ("", 1),
                ("B", 1),
                ("KiB", 1024),
                ("MiB", 1024 * 1024),
                ("GiB", 1024 * 1024 * 1024),
            ],
        )
    }

    fn parse(text: &str) -> Option<Client> {
        let values: HashMap<_, _> = text
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| (key.trim(), value.trim()))
            .collect();
        let mut client = Client {
            device: values.get("drm-pdev")?.to_ascii_lowercase(),
            id: values.get("drm-client-id")?.to_string(),
            // Requested/total memory is deliberately not a resident fallback.
            resident: values
                .get("drm-resident-vram")
                .or_else(|| values.get("drm-memory-vram"))
                .and_then(|v| memory(v)),
            shared: values.get("drm-shared-vram").and_then(|v| memory(v)),
            ..Client::default()
        };
        if client.device.is_empty() || client.id.is_empty() {
            return None;
        }
        for (key, value) in values {
            if let Some(name) = key.strip_prefix("drm-engine-capacity-") {
                if let Some(capacity) = quantity(value, &[("", 1)]).filter(|v| *v > 0) {
                    client.capacities.insert(name.into(), capacity);
                } else {
                    client.invalid_engines = true;
                }
            } else if let Some(name) = key.strip_prefix("drm-engine-") {
                if let Some(ns) = quantity(value, &[("ns", 1)]) {
                    client.engines.insert(name.into(), ns);
                } else {
                    client.invalid_engines = true;
                }
            }
        }
        Some(client)
    }

    #[derive(Default)]
    struct Collection {
        clients: HashMap<(String, String), Client>,
        complete: bool,
    }

    fn collect(proc_root: &Path, identities: &HashMap<u32, u64>) -> Collection {
        let mut result = Collection {
            complete: !identities.is_empty(),
            ..Collection::default()
        };
        for pid in identities.keys() {
            let directory = proc_root.join(pid.to_string()).join("fdinfo");
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                // An exited process contributes no live allocations. A live
                // but unreadable process prevents a misleading partial total.
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    if proc_root.join(pid.to_string()).exists() {
                        result.complete = false;
                    }
                    continue;
                }
                Err(_) => {
                    result.complete = false;
                    continue;
                }
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    result.complete = false;
                    continue;
                };
                let text = match fs::read_to_string(entry.path()) {
                    Ok(text) => text,
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(_) => {
                        result.complete = false;
                        continue;
                    }
                };
                if !text.lines().any(|line| line.starts_with("drm-driver:")) {
                    continue;
                }
                let Some(client) = parse(&text) else {
                    result.complete = false;
                    continue;
                };
                let key = (client.device.clone(), client.id.clone());
                // A DRM client can have duplicated FDs in one process and can
                // be inherited by several children. Count that client once.
                // Prefer the latest FD sample; never sum the duplicates.
                result.clients.insert(key, client);
            }
        }
        result
    }

    #[derive(Default)]
    pub(super) struct Sampler {
        previous: HashMap<(String, String, String), u64>,
        identities: HashMap<u32, u64>,
        known_memory: HashSet<String>,
        known_engines: HashSet<String>,
        sampled_at: Option<Instant>,
        cached: HashMap<String, ProcessGpuUsage>,
    }

    impl Sampler {
        pub(super) fn sample(
            &mut self,
            identities: &HashMap<u32, u64>,
            gpus: &[GpuMemorySnapshot],
        ) -> HashMap<String, ProcessGpuUsage> {
            let now = Instant::now();
            if self.identities == *identities
                && self
                    .sampled_at
                    .is_some_and(|last| now.duration_since(last) < Duration::from_secs(2))
            {
                return self.cached.clone();
            }
            // A PID whose start time changed cannot reuse a previous client's
            // CPU/GPU delta. New children get an initial baseline as well.
            if identities
                .iter()
                .any(|(pid, started)| self.identities.get(pid).is_some_and(|old| old != started))
            {
                self.previous.clear();
            }
            let elapsed_ns = self
                .sampled_at
                .map(|last| now.duration_since(last).as_nanos() as f64);
            self.identities = identities.clone();
            let collection = collect(Path::new("/proc"), identities);
            self.cached = self.evaluate(collection, gpus, elapsed_ns);
            self.sampled_at = Some(now);
            self.cached.clone()
        }

        fn evaluate(
            &mut self,
            collection: Collection,
            gpus: &[GpuMemorySnapshot],
            elapsed_ns: Option<f64>,
        ) -> HashMap<String, ProcessGpuUsage> {
            let mut output = HashMap::new();
            let mut next = HashMap::new();
            for gpu in gpus {
                let Some(device) = Path::new(&gpu.id)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .map(str::to_ascii_lowercase)
                else {
                    continue;
                };
                let clients: Vec<_> = collection
                    .clients
                    .values()
                    .filter(|client| client.device == device)
                    .collect();
                if clients
                    .iter()
                    .any(|c| c.resident.is_some() && c.shared.is_some())
                {
                    self.known_memory.insert(device.clone());
                }
                if clients.iter().any(|c| !c.engines.is_empty()) {
                    self.known_engines.insert(device.clone());
                }
                // Shared buffers may be charged to more than one DRM client,
                // including the compositor. Subtract all shared allocations to
                // report a conservative private-resident lower bound, rather
                // than count the same physical memory more than once.
                let memory_bytes = (collection.complete
                    && gpu.memory_kind == MemoryKind::Dedicated
                    && self.known_memory.contains(&device))
                .then(|| {
                    clients.iter().try_fold(0u64, |sum, client| {
                        sum.checked_add(client.resident?.saturating_sub(client.shared?))
                    })
                })
                .flatten();
                let mut engines = HashMap::<String, f64>::new();
                let mut ready = collection.complete
                    && self.known_engines.contains(&device)
                    && elapsed_ns.is_some_and(|v| v > 0.0);
                for client in clients {
                    if client.invalid_engines {
                        ready = false;
                    }
                    for (engine, current) in &client.engines {
                        let key = (device.clone(), client.id.clone(), engine.clone());
                        let previous = self.previous.get(&key).copied();
                        // The DRM contract allows transient counter regressions.
                        // Retain the high-water mark until counters catch up.
                        let retained = previous.map_or(*current, |old| old.max(*current));
                        next.insert(key, retained);
                        if let Some((previous, elapsed)) =
                            previous.zip(elapsed_ns).filter(|(_, ns)| *ns > 0.0)
                        {
                            let capacity =
                                client.capacities.get(engine).copied().unwrap_or(1) as f64;
                            let percent =
                                current.saturating_sub(previous) as f64 / elapsed / capacity
                                    * 100.0;
                            *engines.entry(engine.clone()).or_default() += percent;
                        } else {
                            ready = false;
                        }
                    }
                }
                // Parallel engines are not additive adapter utilization. Use
                // the busiest engine, as with WDDM/Task Manager accounting.
                let utilization_percent = ready.then(|| {
                    engines
                        .values()
                        .copied()
                        .reduce(f64::max)
                        .unwrap_or(0.0)
                        .clamp(0.0, 100.0)
                });
                output.insert(
                    gpu.id.clone(),
                    ProcessGpuUsage {
                        memory_bytes,
                        utilization_percent,
                        memory_accounting: memory_bytes.map(|_| "private-resident-lower-bound"),
                    },
                );
            }
            self.previous = next;
            output
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn gpu(id: &str) -> GpuMemorySnapshot {
            GpuMemorySnapshot {
                id: format!("/sys/devices/{id}"),
                name: "GPU".into(),
                memory_kind: MemoryKind::Dedicated,
                total_bytes: Some(1024 * 1024 * 1024),
                used_bytes: None,
                available_bytes: None,
                utilization_percent: None,
                temperature_celsius: None,
                power_watts: None,
            }
        }
        fn client(
            device: &str,
            id: &str,
            resident: u64,
            shared: u64,
            gfx: u64,
            compute: u64,
        ) -> Client {
            parse(&format!("drm-driver: amdgpu\ndrm-pdev: {device}\ndrm-client-id: {id}\ndrm-resident-vram: {resident} KiB\ndrm-shared-vram: {shared} KiB\ndrm-engine-gfx: {gfx} ns\ndrm-engine-compute: {compute} ns")).unwrap()
        }
        fn collection(clients: Vec<Client>) -> Collection {
            Collection {
                complete: true,
                clients: clients
                    .into_iter()
                    .map(|c| ((c.device.clone(), c.id.clone()), c))
                    .collect(),
            }
        }
        #[test]
        fn resident_memory_is_not_requested_memory_and_shared_allocations_are_not_double_counted() {
            let gpu = gpu("0000:07:00.0");
            let mut sampler = Sampler::default();
            let mut a = client("0000:07:00.0", "517", 61984, 37056, 10, 10);
            let b = client("0000:07:00.0", "519", 37056, 37056, 10, 10);
            a.resident = Some(61984 * 1024);
            let readings = sampler.evaluate(
                collection(vec![a.clone(), a, b]),
                std::slice::from_ref(&gpu),
                None,
            );
            assert_eq!(readings[&gpu.id].memory_bytes, Some(24928 * 1024));
            assert_eq!(readings[&gpu.id].utilization_percent, None);
            let requested = parse("drm-pdev: 0000:07:00.0\ndrm-client-id: 1\ndrm-total-vram: 16 GiB\ndrm-shared-vram: 0").unwrap();
            assert_eq!(
                sampler.evaluate(
                    collection(vec![requested]),
                    std::slice::from_ref(&gpu),
                    Some(1e9)
                )[&gpu.id]
                    .memory_bytes,
                None
            );
        }
        #[test]
        fn engine_clients_sum_but_parallel_engines_and_capacity_do_not() {
            let gpu = gpu("0000:07:00.0");
            let mut sampler = Sampler::default();
            let a = client("0000:07:00.0", "1", 1, 0, 0, 0);
            let b = client("0000:07:00.0", "2", 1, 0, 0, 0);
            sampler.evaluate(collection(vec![a, b]), std::slice::from_ref(&gpu), None);
            let mut a = client("0000:07:00.0", "1", 1, 0, 100_000_000, 800_000_000);
            let mut b = client("0000:07:00.0", "2", 1, 0, 100_000_000, 800_000_000);
            a.capacities.insert("compute".into(), 2);
            b.capacities.insert("compute".into(), 2);
            let readings = sampler.evaluate(
                collection(vec![a, b]),
                std::slice::from_ref(&gpu),
                Some(1e9),
            );
            assert_eq!(readings[&gpu.id].utilization_percent, Some(80.0));
        }
        #[test]
        fn counters_regressing_do_not_create_a_false_usage_spike() {
            let gpu = gpu("0000:07:00.0");
            let mut sampler = Sampler::default();
            for (ns, expected) in [
                (100_000_000, None),
                (50_000_000, Some(0.0)),
                (110_000_000, Some(1.0)),
            ] {
                let readings = sampler.evaluate(
                    collection(vec![client("0000:07:00.0", "1", 1, 0, ns, 0)]),
                    std::slice::from_ref(&gpu),
                    Some(1e9),
                );
                assert_eq!(readings[&gpu.id].utilization_percent, expected);
            }
        }
        #[test]
        fn unknown_and_new_engine_counters_never_become_a_fake_zero() {
            let gpu = gpu("0000:07:00.0");
            let mut sampler = Sampler::default();
            let first = client("0000:07:00.0", "1", 1, 0, 0, 0);
            sampler.evaluate(
                collection(vec![first.clone()]),
                std::slice::from_ref(&gpu),
                None,
            );
            let invalid =
                parse("drm-pdev: 0000:07:00.0\ndrm-client-id: 1\ndrm-engine-gfx: invalid ns")
                    .unwrap();
            assert_eq!(
                sampler.evaluate(
                    collection(vec![invalid]),
                    std::slice::from_ref(&gpu),
                    Some(1e9)
                )[&gpu.id]
                    .utilization_percent,
                None
            );
            let new = client("0000:07:00.0", "2", 1, 0, 500_000_000, 0);
            assert_eq!(
                sampler.evaluate(
                    collection(vec![first, new]),
                    std::slice::from_ref(&gpu),
                    Some(1e9)
                )[&gpu.id]
                    .utilization_percent,
                None
            );
            assert_eq!(
                sampler.evaluate(collection(vec![]), std::slice::from_ref(&gpu), Some(1e9))
                    [&gpu.id]
                    .utilization_percent,
                Some(0.0)
            );
        }
        #[test]
        fn incomplete_collection_unavailable_fields_and_unified_memory_stay_unknown() {
            let mut gpu = gpu("0000:07:00.0");
            let mut sampler = Sampler::default();
            let mut data = collection(vec![client("0000:07:00.0", "1", 1, 0, 1, 1)]);
            data.complete = false;
            let readings = sampler.evaluate(data, std::slice::from_ref(&gpu), Some(1e9));
            assert_eq!(readings[&gpu.id].memory_bytes, None);
            assert_eq!(readings[&gpu.id].utilization_percent, None);
            gpu.memory_kind = MemoryKind::Unified;
            assert_eq!(
                sampler.evaluate(collection(vec![]), std::slice::from_ref(&gpu), Some(1e9))
                    [&gpu.id]
                    .memory_bytes,
                None
            );
            assert_eq!(memory("18446744073709551615 GiB"), None);
            assert_eq!(memory("-1 KiB"), None);
            assert_eq!(
                parse("drm-driver: amdgpu\ndrm-resident-vram: 1 KiB").map(|c| c.resident),
                None
            );
        }
        #[test]
        fn collect_deduplicates_inherited_fds_and_keeps_devices_separate() {
            let root = std::env::temp_dir()
                .join(format!("hstudio-drm-attribution-{}", uuid::Uuid::new_v4()));
            for pid in [1, 2] {
                fs::create_dir_all(root.join(format!("{pid}/fdinfo"))).unwrap();
            }
            let text = "drm-driver: amdgpu\ndrm-pdev: 0000:07:00.0\ndrm-client-id: 517\ndrm-resident-vram: 12 KiB\ndrm-shared-vram: 0\ndrm-engine-gfx: 5 ns";
            fs::write(root.join("1/fdinfo/23"), text).unwrap();
            fs::write(root.join("1/fdinfo/24"), text).unwrap();
            fs::write(root.join("2/fdinfo/3"), text).unwrap();
            fs::write(root.join("2/fdinfo/4"), text.replace("07:00.0", "11:00.0")).unwrap();
            let data = collect(&root, &HashMap::from([(1, 1), (2, 1)]));
            fs::remove_dir_all(root).unwrap();
            assert!(data.complete);
            assert_eq!(data.clients.len(), 2);
            let gpus = [gpu("0000:07:00.0"), gpu("0000:11:00.0")];
            let result = Sampler::default().evaluate(data, &gpus, None);
            assert_eq!(result[&gpus[0].id].memory_bytes, Some(12 * 1024));
            assert_eq!(result[&gpus[1].id].memory_bytes, Some(12 * 1024));
        }
    }
}
