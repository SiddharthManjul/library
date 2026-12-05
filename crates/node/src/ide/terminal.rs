//! Terminals for the programming workspace: the member's own shell in a pseudo-terminal (ConPTY on Windows),
//! started in the project folder. Output goes to the app as `terminal.output` notifications, base64-encoded
//! because a read can end inside a UTF-8 character. Output is never logged.
use super::{Events, event};
use base64::Engine as _;
use library_core::{ErrorCode, LibraryError};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

/// At most this many terminals at once.
const MAX_TERMINALS: usize = 16;
/// The most a single input call may carry (a large paste).
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

struct Term {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Default)]
pub struct Terminals {
    next: AtomicU64,
    open: Arc<Mutex<HashMap<u64, Term>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn unavailable(msg: &str) -> LibraryError {
    LibraryError::new(ErrorCode::Unavailable, msg)
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(2, 500),
        cols: cols.clamp(2, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// The member's usual shell: PowerShell on Windows, `$SHELL` (or bash) elsewhere.
fn shell() -> CommandBuilder {
    if cfg!(windows) {
        let mut c = CommandBuilder::new("powershell.exe");
        c.arg("-NoLogo");
        c
    } else {
        let sh = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/bash".into());
        let mut c = CommandBuilder::new(sh);
        c.env("TERM", "xterm-256color");
        c.env("COLORTERM", "truecolor");
        c
    }
}

impl Terminals {
    /// Starts a shell in `cwd`. Returns its id.
    pub fn open(
        &self,
        cwd: &Path,
        cols: u16,
        rows: u16,
        events: Events,
    ) -> Result<u64, LibraryError> {
        if lock(&self.open).len() >= MAX_TERMINALS {
            return Err(unavailable("Close a terminal before opening another."));
        }
        let pair = native_pty_system()
            .openpty(size(cols, rows))
            .map_err(|_| unavailable("A terminal could not be started."))?;
        let mut cmd = shell();
        cmd.cwd(cwd);
        // Library's own settings never reach the member's shell.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("LIBRARY_")
            {
                cmd.env_remove(k);
            }
        }
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|_| unavailable("The shell could not be started."))?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|_| unavailable("A terminal could not be started."))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|_| unavailable("A terminal could not be started."))?;
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        lock(&self.open).insert(
            id,
            Term {
                master: pair.master,
                writer,
                killer: child.clone_killer(),
            },
        );
        // Blocking reads on their own thread; the reader ends when the terminal is closed.
        {
            let events = events.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 16 * 1024];
                let b64 = base64::engine::general_purpose::STANDARD;
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let data = b64.encode(&buf[..n]);
                    if events
                        .send(event("terminal.output", json!({"id": id, "data": data})))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        // The shell's exit closes the terminal: on Windows the reader only ends once the pty is dropped.
        {
            let open = self.open.clone();
            std::thread::spawn(move || {
                let code = child.wait().ok().map(|s| s.exit_code());
                lock(&open).remove(&id);
                let _ = events.send(event("terminal.exited", json!({"id": id, "code": code})));
            });
        }
        Ok(id)
    }

    pub fn input(&self, id: u64, data: &str) -> Result<(), LibraryError> {
        if data.len() > MAX_INPUT_BYTES {
            return Err(LibraryError::new(
                ErrorCode::PayloadTooLarge,
                "That is too much to paste at once.",
            ));
        }
        let mut open = lock(&self.open);
        let t = open.get_mut(&id).ok_or_else(gone)?;
        t.writer
            .write_all(data.as_bytes())
            .and_then(|()| t.writer.flush())
            .map_err(|_| gone())
    }

    pub fn resize(&self, id: u64, cols: u16, rows: u16) -> Result<(), LibraryError> {
        let open = lock(&self.open);
        let t = open.get(&id).ok_or_else(gone)?;
        t.master.resize(size(cols, rows)).map_err(|_| gone())
    }

    /// Ends the shell. Its `terminal.exited` notification follows.
    pub fn close(&self, id: u64) -> Result<(), LibraryError> {
        let t = lock(&self.open).remove(&id).ok_or_else(gone)?;
        let mut killer = t.killer;
        let _ = killer.kill();
        Ok(())
    }

    /// Ends every shell (the member closed the project or signed out).
    pub fn close_all(&self) {
        let all: Vec<Term> = lock(&self.open).drain().map(|(_, t)| t).collect();
        for t in all {
            let mut killer = t.killer;
            let _ = killer.kill();
        }
    }
}

fn gone() -> LibraryError {
    LibraryError::new(ErrorCode::NotFound, "That terminal has closed.")
}
