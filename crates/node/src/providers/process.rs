//! Starting a CLI as a child process, the same way on Windows and Linux.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::Command;

/// Variables of ours that never reach a provider's CLI.
fn ours(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("LIBRARY_")
}

/// Finds `name` the way the OS would: on Windows `kiro-cli` may be `kiro-cli.exe`, `.cmd` or `.bat`.
/// A bare name is searched in `PATH`; a path is used as given.
pub fn resolve(binary: &str, path_var: Option<&OsString>) -> Option<PathBuf> {
    let candidate = Path::new(binary);
    let has_dir = candidate.components().count() > 1;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_ascii_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    let try_in = |dir: &Path| -> Option<PathBuf> {
        let base = dir.join(binary);
        std::iter::once(base.clone())
            .chain(exts.iter().filter(|e| !e.is_empty()).map(|e| {
                let mut s = base.clone().into_os_string();
                s.push(e);
                PathBuf::from(s)
            }))
            .find(|p| p.is_file())
    };
    if has_dir {
        return try_in(Path::new(""));
    }
    let paths = path_var.cloned().or_else(|| std::env::var_os("PATH"))?;
    std::env::split_paths(&paths).find_map(|d| try_in(&d))
}

/// A command for `binary` with piped stdio, no console window, and Library's own variables removed.
/// Windows scripts (`.cmd`, `.bat`) cannot be spawned directly, so they run through `cmd /C`.
pub fn command(binary: &Path, args: &[&str], cwd: &Path) -> Command {
    let is_script = cfg!(windows)
        && binary
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let mut cmd = if is_script {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(binary).args(args);
        c
    } else {
        let mut c = Command::new(binary);
        c.args(args);
        c
    };
    cmd.current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(ours) {
            cmd.env_remove(k);
        }
    }
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: a console must not flash up for each CLI.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Runs a CLI to completion in `cwd`: exit code, stdout and stderr. Killed if it outlives `wait`.
pub async fn run_capture(
    binary: &Path,
    args: &[&str],
    cwd: &Path,
    wait: std::time::Duration,
) -> Option<(i32, String, String)> {
    run_capture_env(binary, args, cwd, wait, &[]).await
}
/// [`run_capture`] with extra environment variables for the CLI.
pub async fn run_capture_env(
    binary: &Path,
    args: &[&str],
    cwd: &Path,
    wait: std::time::Duration,
    envs: &[(&str, &str)],
) -> Option<(i32, String, String)> {
    use tokio::io::AsyncReadExt;
    let mut cmd = command(binary, args, cwd);
    cmd.envs(envs.iter().copied());
    let mut child = cmd.spawn().ok()?;
    drop(child.stdin.take());
    let mut out = child.stdout.take()?;
    let mut err = child.stderr.take()?;
    let read = async {
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let _ = tokio::join!(out.read_to_end(&mut o), err.read_to_end(&mut e));
        let status = child.wait().await.ok()?;
        Some((
            status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o).into_owned(),
            String::from_utf8_lossy(&e).into_owned(),
        ))
    };
    tokio::time::timeout(wait, read).await.ok()?
}

/// Runs a CLI to completion and returns its exit code and stdout.
pub async fn run_to_end(
    binary: &Path,
    args: &[&str],
    wait: std::time::Duration,
) -> Option<(i32, String)> {
    run_capture(binary, args, &std::env::temp_dir(), wait)
        .await
        .map(|(c, o, _)| (c, o))
}

/// A scratch folder that is empty when a job starts and gone when it ends, so no job text outlives the job.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> std::io::Result<Self> {
        let p = std::env::temp_dir().join(format!("library-job-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&p)?;
        Ok(Self(long_path(&p)))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `p` with every component in its full form. Windows may hand out the temp folder as an 8.3 short
/// name (`C:\Users\JOHNSM~1\...`), while the CLIs record a folder under its long name; comparing the
/// two would miss. Falls back to `p` when it cannot be resolved.
pub fn long_path(p: &Path) -> PathBuf {
    let Ok(full) = std::fs::canonicalize(p) else {
        return p.to_path_buf();
    };
    // On Windows canonicalize returns a verbatim path (`\\?\C:\...`); a CLI never sees that form.
    let s = full.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => full,
    }
}

/// The member's home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}
