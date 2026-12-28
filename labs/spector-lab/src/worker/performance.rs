//! Optional process measurements. These never enter a deterministic simulation
//! report. The cooperative RSS ceiling covers this process, not PostgreSQL.
use super::{Control, SimulationError, BUILD_ID};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_SAMPLES: usize = 256;
const PERIOD: Duration = Duration::from_millis(250);
const RSS_UNAVAILABLE: &str = "memory_measurement_unavailable";
const RSS_EXCEEDED: &str = "memory_budget_exceeded";

#[derive(Clone)]
pub(super) struct Settings {
    directory: Option<PathBuf>,
    pub time_limit_s: u64,
    rss_limit_mib: Option<u64>,
}

fn limit(raw: Option<std::ffi::OsString>, max: u64) -> anyhow::Result<Option<u64>> {
    raw.map(|s| {
        s.to_str()
            .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|v| (1..=max).contains(v))
            .ok_or_else(|| anyhow::anyhow!("invalid worker resource limit"))
    })
    .transpose()
}

impl Settings {
    pub fn read() -> anyhow::Result<Self> {
        let directory = env::var_os("SPECTOR_LAB_PERF_DIR").map(PathBuf::from);
        if let Some(dir) = &directory {
            private_directory(dir).map_err(|_| anyhow::anyhow!(
                "SPECTOR_LAB_PERF_DIR must be an existing absolute, private, canonical directory owned by this account (0700)"
            ))?;
        }
        let time_limit_s = limit(env::var_os("SPECTOR_LAB_TIME_LIMIT_S"), 900)
            .map_err(|_| anyhow::anyhow!("SPECTOR_LAB_TIME_LIMIT_S requires 1..900"))?
            .unwrap_or(900);
        let rss_limit_mib = limit(env::var_os("SPECTOR_LAB_RSS_LIMIT_MIB"), 1_048_576)
            .map_err(|_| anyhow::anyhow!("SPECTOR_LAB_RSS_LIMIT_MIB requires 1..1048576"))?;
        anyhow::ensure!(
            rss_limit_mib.is_none() || rss_kib().is_some(),
            "SPECTOR_LAB_RSS_LIMIT_MIB requires process RSS measurement support"
        );
        Ok(Self {
            directory,
            time_limit_s,
            rss_limit_mib,
        })
    }

    fn violation(&self, rss: Option<u64>) -> Option<&'static str> {
        let max = self.rss_limit_mib?;
        match rss {
            None => Some(RSS_UNAVAILABLE),
            Some(kib) if kib > max * 1024 => Some(RSS_EXCEEDED),
            _ => None,
        }
    }

    // The blocking worker owns the sampler. Its lifetime cannot outlast the
    // job, even when the engine unwinds or the database progress call stalls.
    pub fn measure<T>(
        &self,
        control: &Control,
        run: impl FnOnce() -> Result<T, SimulationError>,
    ) -> (Result<T, SimulationError>, Observation) {
        let mut obs = Observation::default();
        if self.directory.is_none() && self.rss_limit_mib.is_none() {
            let start = Instant::now();
            let result = run();
            obs.elapsed_us = micros(start);
            return (result, obs);
        }
        let initial = rss_kib();
        obs.record((0, 0, initial), true);
        obs.violation = self.violation(initial);
        if obs.violation.is_some() {
            return (Err(SimulationError::Cancelled), obs);
        }
        let cpu_start = self.directory.as_ref().and_then(|_| process_cpu_ms());
        let start = Instant::now();
        let (result, elapsed_us) = std::thread::scope(|scope| {
            let (done, wait) = mpsc::channel::<()>();
            let trace = &mut obs;
            scope.spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(PERIOD) {
                    let rss = rss_kib();
                    let sample = (micros(start), control.processed(), rss);
                    if !matches!(wait.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        break;
                    }
                    trace.record(sample, false);
                    trace.violation = self.violation(rss);
                    if trace.violation.is_some() {
                        control.cancel();
                        break;
                    }
                }
            });
            let result = run();
            let elapsed = micros(start);
            drop(done);
            (result, elapsed)
        });
        obs.elapsed_us = elapsed_us;
        obs.cpu_ms = cpu_start.and_then(|t| process_cpu_ms()?.checked_sub(t));
        // A final instantaneous measurement can be smaller than earlier RSS.
        let last = rss_kib();
        obs.violation = obs.violation.or_else(|| self.violation(last));
        obs.samples.retain(|r| r.0 < elapsed_us);
        obs.record((elapsed_us, control.processed(), last), true);
        (result, obs)
    }

    pub fn profiling(&self) -> bool {
        self.directory.is_some()
    }

    pub fn publish(
        &self,
        obs: Observation,
        run_id: Uuid,
        scenario_sha256: String,
        total_requests: i64,
    ) -> io::Result<()> {
        let directory = self.directory.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        if obs.violation.is_some() || obs.samples.last().map(|r| r.1) != Some(total_requests as u64)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let data = serde_json::json!({
            "version":1,"kind":"lab_worker_profile","run_id":run_id,
            "scenario_sha256":scenario_sha256,"build":BUILD_ID,
            "platform":env::consts::OS,"arch":env::consts::ARCH,
            "debug_assertions":cfg!(debug_assertions), "total_requests":total_requests,
            "time_limit_s":self.time_limit_s,"rss_limit_mib":self.rss_limit_mib,
            "elapsed_us":obs.elapsed_us,"cpu_ms":obs.cpu_ms,"peak_rss_kib":obs.peak_rss_kib,"samples":obs.samples,
        });
        save(directory, run_id, &serde_json::to_vec(&data)?)
    }
}

fn micros(start: Instant) -> u64 {
    (start.elapsed().as_micros() as u64).max(1)
}

#[derive(Default)]
pub(super) struct Observation {
    pub elapsed_us: u64,
    cpu_ms: Option<u64>,
    pub violation: Option<&'static str>,
    peak_rss_kib: Option<u64>,
    samples: Vec<(u64, u64, Option<u64>)>,
    spacing: u64,
}

impl Observation {
    fn record(&mut self, point: (u64, u64, Option<u64>), endpoint: bool) {
        self.peak_rss_kib = self.peak_rss_kib.max(point.2);
        if !endpoint
            && self
                .samples
                .last()
                .is_some_and(|p| point.0 < p.0 + self.spacing)
        {
            return;
        }
        // Thin prior samples in place, saving the first point and reserving
        // room for the final observation. Check the guard on every reading.
        if !endpoint && self.samples.len() >= MAX_SAMPLES - 1 {
            self.samples = self.samples.iter().step_by(2).copied().collect();
            self.spacing = (self.spacing * 2).max(500_000);
        }
        self.samples.push(point);
    }
}

#[cfg(target_os = "linux")]
fn rss_kib() -> Option<u64> {
    let data = fs::read_to_string("/proc/self/status").ok()?;
    let mut fields = data
        .lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))?
        .split_whitespace();
    let kib = fields.next()?.parse::<u64>().ok()?;
    (kib > 0 && fields.next() == Some("kB")).then_some(kib)
}

#[cfg(target_os = "macos")]
fn rss_kib() -> Option<u64> {
    // ps reports process RSS in KiB. Never expose environment variables or
    // the command line, and never pass a caller-supplied PID or shell text.
    let result = std::process::Command::new("/bin/ps")
        .env_clear()
        .env("LC_ALL", "C")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let kib = std::str::from_utf8(&result.stdout)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    (result.status.success() && kib > 0).then_some(kib)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn rss_kib() -> Option<u64> {
    None
}

#[cfg(unix)]
fn private_directory(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let info = fs::symlink_metadata(dir)?;
    if !dir.is_absolute()
        || !info.is_dir()
        || dir.canonicalize()? != dir
        || info.mode() & 0o777 != 0o700
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "linux")]
    let owned = fs::metadata("/proc/self")?.uid() == info.uid();
    #[cfg(not(target_os = "linux"))]
    let owned = {
        let result = std::process::Command::new("/usr/bin/id")
            .env_clear()
            .arg("-u")
            .output()?;
        result.status.success()
            && std::str::from_utf8(&result.stdout).is_ok_and(|s| s.trim() == info.uid().to_string())
    };
    if !owned {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[cfg(not(unix))]
fn private_directory(_: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

// Atomic no-replace publication. The worker never removes earlier receipts.
// Keep the optional private archive bounded by the same count as the registry.
fn save(dir: &Path, id: Uuid, bytes: &[u8]) -> io::Result<()> {
    private_directory(dir)?;
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        if entry?.path().extension().is_some_and(|e| e == "json") {
            count += 1;
            if count >= crate::model::MAX_RETAINED {
                return Err(io::ErrorKind::StorageFull.into());
            }
        }
    }
    let tmp = dir.join(format!(".{}.tmp", Uuid::new_v4()));
    let target = dir.join(format!("{id}.json"));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = file
        .write_all(bytes)
        .and_then(|()| fs::hard_link(&tmp, target));
    let _ = fs::remove_file(tmp);
    result
}

// /proc/self/stat reports user and system CPU ticks for the whole process.
// The thread-group total can exceed elapsed time. Do not guess a tick rate
// or parse platform-dependent formatted CPU time on unsupported systems.
#[cfg(target_os = "linux")]
fn process_cpu_ms() -> Option<u64> {
    static HZ: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let hz = (*HZ.get_or_init(|| {
        let result = std::process::Command::new("/usr/bin/getconf")
            .env_clear()
            .arg("CLK_TCK")
            .output()
            .ok()?;
        let ticks = std::str::from_utf8(&result.stdout)
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()?;
        (result.status.success() && ticks > 0).then_some(ticks)
    }))?;
    let data = fs::read_to_string("/proc/self/stat").ok()?;
    // Skip pid and parenthesised comm (which can itself contain spaces or
    // parentheses). utime and stime are fields 14 and 15, tail starts at 3.
    let mut fields = data.rsplit_once(") ")?.1.split_whitespace();
    let user = fields.nth(11)?.parse::<u64>().ok()?;
    let sys = fields.next()?.parse::<u64>().ok()?;
    user.checked_add(sys)?.checked_mul(1000)?.checked_div(hz)
}

#[cfg(not(target_os = "linux"))]
fn process_cpu_ms() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Settings {
        Settings {
            directory: None,
            time_limit_s: 900,
            rss_limit_mib: None,
        }
    }

    #[test]
    fn opt_in_limits_require_positive_bounded_integers() {
        assert_eq!(limit(None, 900).unwrap(), None);
        for n in [1, 900] {
            assert_eq!(limit(Some(n.to_string().into()), 900).unwrap(), Some(n));
        }
        for s in [
            "",
            "0",
            "-1",
            "+10",
            "1.1",
            "2000",
            " 1",
            "999999999999999999999999",
        ] {
            assert!(limit(Some(s.into()), 900).is_err());
        }
        let mut limits = standard();
        assert_eq!(limits.violation(None), None);
        limits.rss_limit_mib = Some(16);
        assert_eq!(limits.violation(None), Some(RSS_UNAVAILABLE));
        assert_eq!(limits.violation(Some(16 * 1024)), None);
        assert_eq!(limits.violation(Some(16 * 1024 + 1)), Some(RSS_EXCEEDED));
    }

    #[test]
    fn disabled_profile_preserves_work_result_without_samples() {
        let (out, trace) = standard().measure(&Control::default(), || Ok(7));
        assert_eq!(out.unwrap(), 7);
        assert!(trace.samples.is_empty() && trace.peak_rss_kib.is_none() && trace.cpu_ms.is_none());
    }

    #[test]
    fn thinned_history_preserves_endpoints_and_skipped_rss_peak() {
        let mut trace = Observation::default();
        trace.record((0, 0, None), true);
        for i in 1..3600 {
            trace.record(
                (i * 250_000, i, Some(if i == 1 { 100_000 } else { i })),
                false,
            );
        }
        trace.record((900_000_000, 3600, Some(100)), true);
        assert!(trace.samples.len() <= MAX_SAMPLES);
        assert_eq!(trace.samples.first(), Some(&(0, 0, None)));
        assert_eq!(trace.samples.last(), Some(&(900_000_000, 3600, Some(100))));
        assert!(trace
            .samples
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1));
        assert_eq!(trace.peak_rss_kib, Some(100_000));
        assert!(!trace.samples.iter().any(|s| s.2 == Some(100_000)));
    }

    #[cfg(unix)]
    #[test]
    fn private_profile_is_bounded_atomic_and_never_replaces_files_or_links() {
        use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};
        let path = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("lab-ui05-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let id = Uuid::new_v4();
        let file = path.join(format!("{id}.json"));
        let mut settings = standard();
        settings.directory = Some(path.clone());
        let scenario: spector_simulation::Scenario = serde_json::from_str(include_str!(
            "../../../examples/simulation/riyadh-airport.json"
        ))
        .unwrap();
        let control = Control::default();
        let (output, obs) = settings.measure(&control, || {
            spector_simulation::run(&scenario, None, &control)
        });
        output.unwrap();
        assert_ne!(obs.elapsed_us, 0);
        assert_eq!(obs.samples.first().unwrap().0, 0);
        assert_eq!(obs.samples.last().unwrap().0, obs.elapsed_us);
        assert_eq!(obs.samples.last().unwrap().1, scenario.total_requests());
        settings
            .publish(
                obs,
                id,
                scenario.fingerprint().unwrap(),
                scenario.total_requests() as i64,
            )
            .unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let raw = fs::read(&file).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(data["kind"], "lab_worker_profile");
        assert_eq!(data["run_id"], id.to_string());
        assert_eq!(data["version"], 1);
        assert!(data.get("cpu_ms").is_some());
        assert_eq!(data["scenario_sha256"], scenario.fingerprint().unwrap());
        assert_eq!(data["total_requests"], scenario.total_requests());
        assert_eq!(data.as_object().unwrap().len(), 15);
        assert!(save(&path, id, b"replace").is_err());
        let link = Uuid::new_v4();
        symlink(&file, path.join(format!("{link}.json"))).unwrap();
        assert!(save(&path, link, b"follow").is_err());
        symlink(&path, path.join("alias")).unwrap();
        assert!(save(&path.join("alias"), Uuid::new_v4(), b"follow").is_err());
        assert_eq!(fs::read(&file).unwrap(), raw);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_directory(&path).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        for n in 2..crate::model::MAX_RETAINED {
            fs::write(path.join(format!("{n}.json")), b"").unwrap();
        }
        assert!(save(&path, Uuid::new_v4(), b"x").is_err());
        assert_eq!(
            fs::read_dir(&path).unwrap().count(),
            crate::model::MAX_RETAINED as usize + 1
        );
        fs::remove_dir_all(path).unwrap();
    }
}
