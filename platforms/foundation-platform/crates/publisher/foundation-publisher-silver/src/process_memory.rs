//! How much more memory this process may allocate, read from the kernel at run time.
//!
//! A command that sizes its working set (the HUB export's worker count) must follow the limit of
//! whatever runs it, not a number written beside the code: the Silver lane unit's
//! `MemoryMax=16G` (`infra/systemd/foundation-silver-refresh@.service`, counted by
//! `tools/host-memory-budget.contract.json`), a container's `--memory`, or a host with no cap.
//! Linux publishes that limit as the process's cgroup: `memory.max` and the soft `memory.high`
//! (cgroup v2), or `memory.limit_in_bytes` (v1) on the cgroup `/proc/self/cgroup` names, and on every ancestor,
//! since a slice's cap bounds everything under it. A limit is a share of the whole cgroup, so what
//! is left is the limit minus the cgroup's current usage. The host's `MemAvailable` bounds it too.
use foundation_shared_kernel::settings;
use std::path::{Path, PathBuf};

const CGROUP_V2_ROOT: &str = "/sys/fs/cgroup";
const CGROUP_V1_MEMORY_ROOT: &str = "/sys/fs/cgroup/memory";
/// cgroup v1 writes "no limit" as a page-rounded `i64::MAX`; anything this large is no limit.
const CGROUP_V1_UNLIMITED: u64 = 1 << 62;

/// What workers may take of the memory left: the rest absorbs what a caller does not count — the
/// allocator's per-thread arenas keeping freed buffers, decoders, readers and the process itself.
const WORKER_SHARE_NUMERATOR: u64 = 3;
const WORKER_SHARE_DENOMINATOR: u64 = 4;

/// How many workers run at once on `cores` cores with `available` bytes left.
///
/// As many as the cores, while `held_once` (memory the caller holds however many workers run) and
/// `per_worker` bytes for each fit in three quarters of what is left (`available_bytes`). At least
/// one; one when the memory is unknown (`None`, a platform that publishes no limit), the one count
/// that cannot hold more than a sequential run always did. Every command that runs work side by
/// side sizes it here, so the rule is one (the HUB export's parts, the land lanes' regions).
#[must_use]
pub fn workers_that_fit(
    cores: usize,
    available: Option<u64>,
    held_once: u64,
    per_worker: u64,
) -> usize {
    let Some(available) = available else {
        return 1;
    };
    let share = available / WORKER_SHARE_DENOMINATOR * WORKER_SHARE_NUMERATOR;
    let by_memory = share.saturating_sub(held_once) / per_worker.max(1);
    usize::try_from(by_memory)
        .unwrap_or(usize::MAX)
        .min(cores)
        .max(1)
}

/// The most memory this process's cgroup has held since it was made (cgroup v2 `memory.peak`).
///
/// A command sizes parallel work from what one unit of it actually took. `None` without it
/// (cgroup v1, a kernel before 5.19, not Linux).
///
/// On ECS, where a container's cgroup shows no peak of its own, it is the task's: the sum of its
/// containers' `memory_stats.max_usage` from the task metadata endpoint ([`ECS_METADATA_ENV`]),
/// the same source [`available_bytes`] falls back to (W138, 2026-12-11: every Fargate run's peak
/// read `None`, so the land lanes' regions ran one at a time and the summaries' peaks were null).
#[must_use]
pub fn cgroup_peak_bytes() -> Option<u64> {
    cgroup_peak_bytes_from(&|path| std::fs::read_to_string(path).ok()).or_else(ecs_task_peak)
}

/// The ECS task's peak memory: the sum of its containers' `memory_stats.max_usage`; `None` off
/// ECS, or when no container reports one.
fn ecs_task_peak() -> Option<u64> {
    let base = settings::one(ECS_METADATA_ENV).ok().flatten()?;
    task_peak_bytes(&ecs_get(&base, "/task/stats")?)
}

/// [`cgroup_peak_bytes`] over an injected file reader.
pub fn cgroup_peak_bytes_from(read: &dyn Fn(&Path) -> Option<String>) -> Option<u64> {
    let text = read(Path::new("/proc/self/cgroup"))?;
    let path = text.lines().find_map(|line| line.strip_prefix("0::"))?;
    if path.split('/').any(|segment| segment == "..") {
        return None;
    }
    let file = Path::new(CGROUP_V2_ROOT)
        .join(path.trim_start_matches('/'))
        .join("memory.peak");
    read(&file)?.trim().parse::<u64>().ok()
}

/// The variable the ECS agent sets in every container of a task: the base URI of the task metadata
/// endpoint version 4.
///
/// `${ECS_CONTAINER_METADATA_URI_V4}/task` answers the task's `Limits` ("The resource limits
/// specified at the task levels such as CPU (expressed in vCPUs) and memory", in MiB) and
/// `${...}/task/stats` each container's Docker stats, `memory_stats.usage` among them
/// (<https://docs.aws.amazon.com/AmazonECS/latest/developerguide/task-metadata-endpoint-v4-fargate.html>).
/// A container on ECS Fargate sees no limit of its own in its cgroup (the task's is on the cgroup
/// above it) and the micro VM's memory in `/proc/meminfo`, so the endpoint is where its real limit
/// is, as a JVM's container support reads it (W129, 2026-12-05).
pub const ECS_METADATA_ENV: &str = "ECS_CONTAINER_METADATA_URI_V4";

/// How long a metadata request may take: the agent answers on the task's own link-local address.
const ECS_METADATA_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

const MIB: u64 = 1024 * 1024;

/// The bytes this process may still allocate.
///
/// Its cgroup chain's smallest headroom where the cgroup shows a limit, else its ECS task's (the
/// task's memory limit minus what its containers use, [`ECS_METADATA_ENV`]), each held to the
/// host's `MemAvailable`, which alone bounds it last. `None` when the platform publishes none of
/// them (not Linux).
#[must_use]
pub fn available_bytes() -> Option<u64> {
    available_bytes_with(
        &|path| std::fs::read_to_string(path).ok(),
        &ecs_task_headroom,
    )
}

/// [`available_bytes`] off ECS: the cgroup and the host only.
pub fn available_bytes_from(read: &dyn Fn(&Path) -> Option<String>) -> Option<u64> {
    available_bytes_with(read, &|| None)
}

/// [`available_bytes`] over an injected file reader and ECS task headroom.
pub fn available_bytes_with(
    read: &dyn Fn(&Path) -> Option<String>,
    ecs_task: &dyn Fn() -> Option<u64>,
) -> Option<u64> {
    let cgroup = read(Path::new("/proc/self/cgroup"))
        .and_then(|text| cgroup_headroom(&text, read))
        .or_else(ecs_task);
    let host = read(Path::new("/proc/meminfo")).and_then(|text| mem_available(&text));
    match (cgroup, host) {
        (Some(cgroup), Some(host)) => Some(cgroup.min(host)),
        (one, other) => one.or(other),
    }
}

/// The ECS task's memory limit minus what its containers use now; `None` off ECS, or when the
/// endpoint states no task limit. A task whose stats cannot be read counts as using nothing.
#[must_use]
pub fn ecs_task_headroom() -> Option<u64> {
    let base = settings::one(ECS_METADATA_ENV).ok().flatten()?;
    let limit = task_limit_bytes(&ecs_get(&base, "/task")?)?;
    let used = ecs_get(&base, "/task/stats")
        .and_then(|stats| task_usage_bytes(&stats))
        .unwrap_or(0);
    Some(limit.saturating_sub(used))
}

/// The ECS task's vCPUs (`Limits.CPU`, whole, at least one); `None` off ECS, or when the endpoint
/// states no task CPU.
///
/// A container on ECS Fargate sees no CPU quota of its own either (the task's is on the cgroup
/// above it) and the micro VM's threads, which can be more than the task's vCPUs: a 4 vCPU task of
/// the 실거래 Gold build opened `DuckDB` at 8 threads on some hosts and 4 on others (2026-12-11, runs
/// 10149764 and dd8bb03d at 8, 6ced60f3 and ec9f2a2e at 4), and 10149764 was killed for memory in
/// its 16 GiB task where 6ced60f3 at 4 peaked at 13 GB.
#[must_use]
pub fn ecs_task_cpus() -> Option<i64> {
    let base = settings::one(ECS_METADATA_ENV).ok().flatten()?;
    task_limit_cpus(&ecs_get(&base, "/task")?)
}

/// `Limits.CPU` (vCPUs) of a task metadata answer, rounded down, at least one.
fn task_limit_cpus(task: &str) -> Option<i64> {
    let value: serde_json::Value = serde_json::from_str(task).ok()?;
    value
        .get("Limits")?
        .get("CPU")?
        .as_f64()
        .filter(|cpus| cpus.is_finite() && *cpus > 0.0)
        .map(|cpus| {
            #[allow(clippy::cast_possible_truncation)]
            let whole = cpus.floor() as i64;
            whole.max(1)
        })
}

/// `Limits.Memory` (MiB) of a task metadata answer, in bytes.
fn task_limit_bytes(task: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(task).ok()?;
    value
        .get("Limits")?
        .get("Memory")?
        .as_f64()
        .filter(|mib| mib.is_finite() && *mib > 0.0)
        .map(|mib| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let whole = mib as u64;
            whole.saturating_mul(MIB)
        })
}

/// The sum of every container's `memory_stats.max_usage` of a task stats answer; `None` when no
/// container reports one.
fn task_peak_bytes(stats: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(stats).ok()?;
    let peaks: Vec<u64> = value
        .as_object()?
        .values()
        .filter_map(|container| container.get("memory_stats")?.get("max_usage")?.as_u64())
        .collect();
    (!peaks.is_empty()).then(|| peaks.iter().sum())
}

/// The sum of every container's usage less its page cache, in a task stats answer:
/// `memory_stats.usage` less `stats`' [`PAGE_CACHE_KEYS`]. W121g 2026-12-11: `usage` held the page
/// cache of the Parquet a vintage had written, so the next vintage's `DuckDB` opened with a 135 MiB
/// limit in a 16 GB task and failed; with only the inactive file cache taken off (#2354), the cache
/// that vintage read back counted (active) and the one after opened with 726 MiB.
fn task_usage_bytes(stats: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(stats).ok()?;
    let containers = value.as_object()?;
    Some(
        containers
            .values()
            .filter_map(|container| {
                let memory = container.get("memory_stats")?;
                let usage = memory.get("usage")?.as_u64()?;
                let cache = memory
                    .get("stats")
                    .and_then(|stats| {
                        PAGE_CACHE_KEYS
                            .iter()
                            .find_map(|key| stats.get(*key)?.as_u64())
                    })
                    .unwrap_or(0);
                Some(usage.saturating_sub(cache))
            })
            .sum(),
    )
}

/// The body of `GET <base><path>` on the metadata endpoint, a plain-HTTP link-local address; `None`
/// on any failure or a status other than 200.
fn ecs_get(base: &str, path: &str) -> Option<String> {
    use std::io::{Read as _, Write as _};

    let (authority, prefix) = split_http_uri(base)?;
    let address = std::net::ToSocketAddrs::to_socket_addrs(&authority)
        .ok()?
        .next()?;
    let mut stream = std::net::TcpStream::connect_timeout(&address, ECS_METADATA_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(ECS_METADATA_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(ECS_METADATA_TIMEOUT)).ok()?;
    write!(
        stream,
        "GET {prefix}{path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    http_body(&answer).map(str::to_owned)
}

/// The authority (`host:port`, port 80 when none) and the path of a plain `http://` URI.
fn split_http_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("http://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.is_empty() {
        return None;
    }
    let authority = if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:80")
    };
    let path = format!("/{}", path.trim_end_matches('/'));
    Some((authority, if path == "/" { String::new() } else { path }))
}

/// The body of an HTTP answer whose status is 200.
fn http_body(answer: &str) -> Option<&str> {
    let (head, body) = answer.split_once("\r\n\r\n")?;
    let status = head.lines().next()?.split_whitespace().nth(1)?;
    (status == "200").then_some(body)
}

/// The smallest `limit − usage` over the process's cgroup and its ancestors; `None` when no level
/// sets a limit.
fn cgroup_headroom(self_cgroup: &str, read: &dyn Fn(&Path) -> Option<String>) -> Option<u64> {
    // cgroup v2 has one hierarchy, written as `0::<path>`. Its soft bound `memory.high` counts as a
    // limit too: past it the kernel throttles the cgroup (root ADR-0455 renders a unit's MemoryHigh).
    if let Some(path) = self_cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
    {
        let root = Path::new(CGROUP_V2_ROOT);
        let usage = Usage {
            file: "memory.current",
            cache: "file",
        };
        let hard = smallest_headroom(root, path, "memory.max", &usage, read);
        let soft = smallest_headroom(root, path, "memory.high", &usage, read);
        return match (hard, soft) {
            (Some(hard), Some(soft)) => Some(hard.min(soft)),
            (one, other) => one.or(other),
        };
    }
    // cgroup v1 has a memory hierarchy, written as `<id>:<controllers>:<path>`.
    let path = self_cgroup.lines().find_map(|line| {
        let mut fields = line.splitn(3, ':');
        let _id = fields.next()?;
        let controllers = fields.next()?;
        controllers
            .split(',')
            .any(|controller| controller == "memory")
            .then(|| fields.next())
            .flatten()
    })?;
    smallest_headroom(
        Path::new(CGROUP_V1_MEMORY_ROOT),
        path,
        "memory.limit_in_bytes",
        &Usage {
            file: "memory.usage_in_bytes",
            cache: "total_cache",
        },
        read,
    )
}

/// The page cache's key in a container's Docker `memory_stats.stats`: cgroup v2 `file`, v1
/// `total_cache` (hierarchical) or `cache`. The kernel reclaims every page of it, read again or not,
/// before it fails an allocation, so it is memory a `DuckDB` may still take.
const PAGE_CACHE_KEYS: [&str; 3] = ["file", "total_cache", "cache"];

/// Where a cgroup level states its usage, and the `memory.stat` key of its page cache
/// ([`PAGE_CACHE_KEYS`]): usage less that cache is what the processes hold.
struct Usage {
    file: &'static str,
    cache: &'static str,
}

impl Usage {
    /// What the processes of the cgroup at `level` hold: its usage less its page cache.
    fn working_set(&self, level: &Path, read: &dyn Fn(&Path) -> Option<String>) -> u64 {
        let usage = read(&level.join(self.file))
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let cache = read(&level.join("memory.stat"))
            .and_then(|text| {
                text.lines().find_map(|line| {
                    let (key, value) = line.split_once(' ')?;
                    (key == self.cache).then(|| value.trim().parse::<u64>().ok())?
                })
            })
            .unwrap_or(0);
        usage.saturating_sub(cache)
    }
}

fn smallest_headroom(
    root: &Path,
    cgroup_path: &str,
    limit_file: &str,
    usage: &Usage,
    read: &dyn Fn(&Path) -> Option<String>,
) -> Option<u64> {
    let mut directory: PathBuf = root.to_path_buf();
    let mut levels = vec![directory.clone()];
    for segment in cgroup_path.split('/').filter(|segment| !segment.is_empty()) {
        // A path that climbs is not a cgroup this process is in; read nothing outside the root.
        if segment == ".." {
            return None;
        }
        directory.push(segment);
        levels.push(directory.clone());
    }
    levels
        .iter()
        .filter_map(|level| {
            let limit = read(&level.join(limit_file))?
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|limit| *limit < CGROUP_V1_UNLIMITED)?;
            Some(limit.saturating_sub(usage.working_set(level, read)))
        })
        .min()
}

/// `MemAvailable` of `/proc/meminfo`, in bytes.
fn mem_available(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let mut fields = line.split_whitespace();
    let value = fields.next()?.parse::<u64>().ok()?;
    match fields.next() {
        Some("kB") => value.checked_mul(1024),
        None => Some(value),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn workers_fit_the_cores_and_three_quarters_of_the_memory_left() {
        assert_eq!(workers_that_fit(20, Some(256 * GIB), 0, 300 * MIB), 20);
        // 16 GiB left: 12 GiB share, 300 MiB each → 40, bounded by 8 cores.
        assert_eq!(workers_that_fit(8, Some(16 * GIB), 0, 300 * MIB), 8);
        // 1 GiB left: 768 MiB share − 168 MiB held = 600 MiB → 2 of 300 MiB.
        assert_eq!(workers_that_fit(20, Some(GIB), 168 * MIB, 300 * MIB), 2);
        assert_eq!(workers_that_fit(20, Some(MIB), 0, 300 * MIB), 1);
        assert_eq!(workers_that_fit(20, None, 0, MIB), 1);
        assert_eq!(workers_that_fit(0, Some(GIB), 0, MIB), 1);
    }

    #[test]
    fn the_peak_is_the_own_cgroups_memory_peak() {
        let files = BTreeMap::from([
            (
                "/proc/self/cgroup".to_owned(),
                "0::/system.slice/lane.service\n".to_owned(),
            ),
            (
                "/sys/fs/cgroup/system.slice/lane.service/memory.peak".to_owned(),
                "310378496\n".to_owned(),
            ),
        ]);
        let read = |path: &Path| {
            files
                .get(&path.to_string_lossy().replace('\\', "/"))
                .cloned()
        };
        assert_eq!(cgroup_peak_bytes_from(&read), Some(310_378_496));
        let v1 = |path: &Path| {
            (path == Path::new("/proc/self/cgroup")).then(|| "4:memory:/lane\n".to_owned())
        };
        assert_eq!(cgroup_peak_bytes_from(&v1), None);
    }

    const GIB: u64 = 1024 * 1024 * 1024;

    fn files(entries: &[(&str, String)]) -> impl Fn(&Path) -> Option<String> {
        let map: BTreeMap<PathBuf, String> = entries
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.clone()))
            .collect();
        move |path| map.get(path).cloned()
    }

    fn unit(path: &str) -> String {
        format!("{CGROUP_V2_ROOT}/system.slice/foundation-silver-refresh@x.service/{path}")
    }

    #[test]
    fn a_systemd_unit_cap_leaves_its_limit_minus_its_usage() {
        let read = files(&[
            (
                "/proc/self/cgroup",
                "0::/system.slice/foundation-silver-refresh@x.service\n".to_owned(),
            ),
            (&unit("memory.max"), format!("{}\n", 16 * GIB)),
            (&unit("memory.current"), format!("{GIB}\n")),
            (
                &format!("{CGROUP_V2_ROOT}/system.slice/memory.max"),
                "max\n".to_owned(),
            ),
            ("/proc/meminfo", "MemAvailable:   104857600 kB\n".to_owned()),
        ]);
        assert_eq!(available_bytes_from(&read), Some(15 * GIB));
    }

    #[test]
    fn a_units_memory_high_bounds_it_below_its_max() {
        let read = files(&[
            (
                "/proc/self/cgroup",
                "0::/system.slice/foundation-silver-refresh@x.service\n".to_owned(),
            ),
            (&unit("memory.max"), format!("{}\n", 16 * GIB)),
            (&unit("memory.high"), format!("{}\n", 14 * GIB)),
            (&unit("memory.current"), format!("{GIB}\n")),
            ("/proc/meminfo", "MemAvailable:   104857600 kB\n".to_owned()),
        ]);
        assert_eq!(available_bytes_from(&read), Some(13 * GIB));
    }

    #[test]
    fn on_ecs_the_task_s_limit_is_read_where_the_cgroup_shows_none() {
        // ECS Fargate: the container's cgroup sets no limit and /proc/meminfo is the micro VM's.
        let read = files(&[
            ("/proc/self/cgroup", "0::/\n".to_owned()),
            ("/sys/fs/cgroup/memory.max", "max\n".to_owned()),
            ("/proc/meminfo", "MemAvailable:   33554432 kB\n".to_owned()),
        ]);
        assert_eq!(available_bytes_from(&read), Some(32 * GIB));
        assert_eq!(
            available_bytes_with(&read, &|| Some(15 * GIB)),
            Some(15 * GIB)
        );
        // A cgroup that shows a limit is the process's own and wins over the task's.
        let capped = files(&[
            ("/proc/self/cgroup", "0::/\n".to_owned()),
            ("/sys/fs/cgroup/memory.max", format!("{}", 4 * GIB)),
            ("/proc/meminfo", "MemAvailable:   33554432 kB\n".to_owned()),
        ]);
        assert_eq!(
            available_bytes_with(&capped, &|| Some(15 * GIB)),
            Some(4 * GIB)
        );
    }

    #[test]
    fn the_task_metadata_answers_are_read_as_aws_documents_them() {
        // The shape of the v4 Fargate examples: Limits in vCPU and MiB, stats keyed by container.
        let task = r#"{"Cluster":"synthetic","Limits":{"CPU":4,"Memory":16384},"Containers":[]}"#;
        assert_eq!(task_limit_bytes(task), Some(16 * GIB));
        assert_eq!(task_limit_bytes(r#"{"Cluster":"synthetic"}"#), None);
        assert_eq!(task_limit_cpus(task), Some(4));
        assert_eq!(
            task_limit_cpus(r#"{"Limits":{"CPU":0.25,"Memory":512}}"#),
            Some(1),
            "a quarter vCPU still runs one thread"
        );
        assert_eq!(task_limit_cpus(r#"{"Cluster":"synthetic"}"#), None);
        let stats = r#"{"a1":{"memory_stats":{"usage":1073741824}},"b2":{"memory_stats":{"usage":536870912}},"c3":null}"#;
        assert_eq!(task_usage_bytes(stats), Some(GIB + GIB / 2));
        let peaks = r#"{"a1":{"memory_stats":{"usage":1,"max_usage":2147483648}},"b2":{"memory_stats":{"max_usage":1073741824}},"c3":null}"#;
        assert_eq!(task_peak_bytes(peaks), Some(3 * GIB));
        assert_eq!(task_peak_bytes(stats), None, "no container reports a peak");
        assert_eq!(
            split_http_uri("http://169.254.170.2/v4/synthetic-id"),
            Some(("169.254.170.2:80".to_owned(), "/v4/synthetic-id".to_owned()))
        );
        assert_eq!(
            split_http_uri("http://127.0.0.1:51678/v4/x/"),
            Some(("127.0.0.1:51678".to_owned(), "/v4/x".to_owned()))
        );
        assert_eq!(split_http_uri("https://169.254.170.2/v4/x"), None);
        assert_eq!(http_body("HTTP/1.1 200 OK\r\nA: b\r\n\r\n{}"), Some("{}"));
        assert_eq!(http_body("HTTP/1.1 404 Not Found\r\n\r\n{}"), None);
    }

    #[test]
    fn the_page_cache_is_not_usage() {
        // W121g 2026-12-11: a vintage wrote its Parquet and read it back, the page cache filled the
        // task's usage, and the next vintage's DuckDB opened with 135 MiB (then, with only the inactive
        // cache taken off, 726 MiB) of a 16 GB task. Docker's stats as Fargate gives them: cgroup v2
        // `stats.file` (active and inactive alike), v1 `total_cache`.
        let cached = r#"{"a1":{"memory_stats":{"usage":12884901888,"stats":{"file":10737418240,"inactive_file":1073741824}}},"b2":{"memory_stats":{"usage":1073741824,"stats":{"total_cache":536870912}}}}"#;
        assert_eq!(task_usage_bytes(cached), Some(2 * GIB + GIB / 2));
        let over = r#"{"a1":{"memory_stats":{"usage":1,"stats":{"inactive_file":2}}}}"#;
        assert_eq!(task_usage_bytes(over), Some(0));
        let read = files(&[
            (
                "/proc/self/cgroup",
                "0::/system.slice/foundation-silver-refresh@x.service\n".to_owned(),
            ),
            (&unit("memory.max"), format!("{}\n", 16 * GIB)),
            (&unit("memory.current"), format!("{}\n", 12 * GIB)),
            (
                &unit("memory.stat"),
                format!(
                    "anon 2147483648\nfile 10737418240\ninactive_file {}\n",
                    10 * GIB
                ),
            ),
        ]);
        assert_eq!(available_bytes_from(&read), Some(14 * GIB));
    }

    #[test]
    fn a_tighter_ancestor_or_host_wins() {
        let read = files(&[
            ("/proc/self/cgroup", "0::/a.slice/b.service\n".to_owned()),
            (
                &format!("{CGROUP_V2_ROOT}/a.slice/b.service/memory.max"),
                format!("{}", 16 * GIB),
            ),
            (
                &format!("{CGROUP_V2_ROOT}/a.slice/memory.max"),
                format!("{}", 8 * GIB),
            ),
            (
                &format!("{CGROUP_V2_ROOT}/a.slice/memory.current"),
                format!("{}", 2 * GIB),
            ),
            ("/proc/meminfo", "MemAvailable:   104857600 kB\n".to_owned()),
        ]);
        assert_eq!(available_bytes_from(&read), Some(6 * GIB));
        let read = files(&[
            ("/proc/self/cgroup", "0::/\n".to_owned()),
            ("/sys/fs/cgroup/memory.max", format!("{}", 16 * GIB)),
            ("/proc/meminfo", "MemAvailable:   4194304 kB\n".to_owned()),
        ]);
        assert_eq!(available_bytes_from(&read), Some(4 * GIB));
    }

    #[test]
    fn no_limit_falls_back_to_the_host_and_then_to_unknown() {
        let read = files(&[
            ("/proc/self/cgroup", "0::/user.slice\n".to_owned()),
            ("/sys/fs/cgroup/user.slice/memory.max", "max\n".to_owned()),
            (
                "/proc/meminfo",
                "MemTotal: 1 kB\nMemAvailable: 2048 kB\n".to_owned(),
            ),
        ]);
        assert_eq!(available_bytes_from(&read), Some(2 * 1024 * 1024));
        assert_eq!(available_bytes_from(&files(&[])), None);
    }

    #[test]
    fn cgroup_v1_reads_the_memory_hierarchy_and_its_unlimited_marker() {
        let read = files(&[
            (
                "/proc/self/cgroup",
                "5:cpu,cpuacct:/x\n4:memory:/docker/abc\n".to_owned(),
            ),
            (
                "/sys/fs/cgroup/memory/docker/abc/memory.limit_in_bytes",
                format!("{}", 4 * GIB),
            ),
            (
                "/sys/fs/cgroup/memory/docker/abc/memory.usage_in_bytes",
                format!("{GIB}"),
            ),
            (
                "/sys/fs/cgroup/memory/memory.limit_in_bytes",
                // v1's "no limit": i64::MAX rounded down to a 4 KiB page.
                ((u64::MAX >> 1) & !4095).to_string(),
            ),
        ]);
        assert_eq!(available_bytes_from(&read), Some(3 * GIB));
    }

    #[test]
    fn a_climbing_cgroup_path_reads_nothing() {
        let read = files(&[
            ("/proc/self/cgroup", "0::/../escape\n".to_owned()),
            ("/sys/fs/cgroup/memory.max", format!("{GIB}")),
        ]);
        assert_eq!(available_bytes_from(&read), None);
    }
}
