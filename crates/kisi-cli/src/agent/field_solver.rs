//! Execute optional field solvers in separate working directories.

use kisi_core::parasitics::SolverJob;
use serde_json::Value;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

struct WorkDir(PathBuf);

impl WorkDir {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        loop {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("kisi-field-{}-{index}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn solve(job: SolverJob) -> Result<Value, String> {
    let scratch = WorkDir::new()?;
    for input in job.files {
        fs::write(scratch.0.join(&input.path), input.content).map_err(|e| format!("{}: {e}", input.path))?;
    }
    let mut executable = PathBuf::from(std::env::var_os(&job.override_env).unwrap_or_else(|| job.executable.into()));
    if executable.is_relative() && executable.components().count() > 1 {
        executable = std::env::current_dir().map_err(|e| e.to_string())?.join(executable);
    }
    let log_path = scratch.0.join("solver.log");
    let log = fs::File::create(&log_path).map_err(|e| format!("field solver log: {e}"))?;
    let err = log.try_clone().map_err(|e| format!("field solver log: {e}"))?;
    let mut command = Command::new(&executable);
    command.args(job.args).current_dir(&scratch.0).stdin(Stdio::null()).stdout(log).stderr(err);
    if let Some(threads) = job.rayon_threads {
        command.env("RAYON_NUM_THREADS", threads.to_string());
    }
    let status = command
        .status()
        .map_err(|e| format!("{}: {e}; set {} to the installed solver", executable.display(), job.override_env))?;
    if !status.success() {
        let mut tail = Vec::new();
        if let Ok(mut log) = fs::File::open(log_path) {
            let offset = log.metadata().map_or(0, |m| m.len().saturating_sub(1000));
            let _ = log.seek(SeekFrom::Start(offset)).and_then(|_| log.read_to_end(&mut tail));
        }
        return Err(format!("{} failed ({status}): {}", executable.display(), String::from_utf8_lossy(&tail).trim()));
    }
    let report =
        fs::read(scratch.0.join("result.json")).map_err(|e| format!("{} report: {e}", executable.display()))?;
    serde_json::from_slice(&report).map_err(|e| format!("{} report: {e}", executable.display()))
}
