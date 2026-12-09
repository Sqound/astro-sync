//! An FTP source held in memory, standing for a Vespera in the tests of this
//! crate and of the application: a tree of files, a connection that can be
//! told to drop after some bytes, and a device that can be made unreachable.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard};

use super::ftp::{FtpError, FtpSource, RemoteEntry};

#[derive(Debug, Default)]
struct MemoryState {
    files: BTreeMap<String, Vec<u8>>,
    /// The next retrievals lose the connection after this many bytes.
    drop_after: Option<u64>,
    drops_left: usize,
    unreachable: bool,
    blocked: bool,
    connections: usize,
    retrievals: Vec<(String, u64)>,
}

/// The fake device. Every clone is the same device: the "connections" the
/// [`MemoryFtp::connector`] opens share its files and its log.
#[derive(Debug, Clone, Default)]
pub struct MemoryFtp {
    state: Arc<Mutex<MemoryState>>,
}

/// A remote path without its leading and trailing slashes (`""` for the
/// root).
fn normalize(path: &str) -> String {
    path.trim_matches('/').to_string()
}

impl MemoryFtp {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Puts a file at `path` (`/obs/01-images-initial/img-0001.tiff`); its
    /// folders exist through it.
    pub fn add_file(&self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.state().files.insert(normalize(path), bytes.into());
    }

    /// The next retrieval loses the connection after `bytes` bytes.
    pub fn drop_once_after(&self, bytes: u64) {
        self.drop_after(bytes, 1);
    }

    /// The next `times` retrievals lose the connection after `bytes` bytes.
    pub fn drop_after(&self, bytes: u64, times: usize) {
        let mut state = self.state();
        state.drop_after = Some(bytes);
        state.drops_left = times;
    }

    /// Whether a new connection fails as a device out of reach.
    pub fn set_unreachable(&self, unreachable: bool) {
        self.state().unreachable = unreachable;
    }

    /// Whether a new connection fails as the system's refusal of the local
    /// network (macOS's Local Network privacy).
    pub fn set_blocked(&self, blocked: bool) {
        self.state().blocked = blocked;
    }

    /// How many connections [`MemoryFtp::connector`] opened.
    #[must_use]
    pub fn connections(&self) -> usize {
        self.state().connections
    }

    /// Every retrieval asked: the path and the offset.
    #[must_use]
    pub fn retrievals(&self) -> Vec<(String, u64)> {
        self.state().retrievals.clone()
    }

    /// What `copy_observations` is given to connect: each call is a new
    /// connection to this device.
    pub fn connector(&self) -> impl FnMut() -> Result<Box<dyn FtpSource>, FtpError> + use<> {
        let device = self.clone();
        move || {
            let mut state = device.state();
            if state.blocked {
                return Err(FtpError::LocalNetworkBlocked("No route to host".into()));
            }
            if state.unreachable {
                return Err(FtpError::Unreachable("the fake device is off".into()));
            }
            state.connections += 1;
            drop(state);
            Ok(Box::new(device.clone()) as Box<dyn FtpSource>)
        }
    }
}

impl FtpSource for MemoryFtp {
    fn list(&mut self, dir: &str) -> Result<Vec<RemoteEntry>, FtpError> {
        let dir = normalize(dir);
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let state = self.state();
        let mut entries: BTreeMap<String, RemoteEntry> = BTreeMap::new();
        for (path, bytes) in &state.files {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((folder, _)) => {
                    entries.entry(folder.to_string()).or_insert(RemoteEntry {
                        name: folder.to_string(),
                        is_dir: true,
                        size: 0,
                    });
                }
                None => {
                    entries.insert(
                        rest.to_string(),
                        RemoteEntry {
                            name: rest.to_string(),
                            is_dir: false,
                            size: bytes.len() as u64,
                        },
                    );
                }
            }
        }
        if entries.is_empty() && !dir.is_empty() {
            return Err(FtpError::Refused {
                command: "MLSD".into(),
                code: 550,
                message: "no such folder".into(),
            });
        }
        Ok(entries.into_values().collect())
    }

    fn retrieve(
        &mut self,
        path: &str,
        offset: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, FtpError> {
        let (bytes, drop_after) =
            {
                let mut state = self.state();
                state.retrievals.push((path.to_string(), offset));
                let bytes = state.files.get(&normalize(path)).cloned().ok_or_else(|| {
                    FtpError::Refused {
                        command: "RETR".into(),
                        code: 550,
                        message: "no such file".into(),
                    }
                })?;
                let drop_after = if state.drops_left > 0 {
                    state.drops_left -= 1;
                    state.drop_after
                } else {
                    None
                };
                (bytes, drop_after)
            };
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let rest = &bytes[start..];
        let sent = drop_after.map_or(rest.len(), |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX).min(rest.len())
        });
        // Small pieces, as a network gives them, so that a stop between two
        // pieces is seen.
        for piece in rest[..sent].chunks(4096) {
            out.write_all(piece).map_err(FtpError::Local)?;
            progress(piece.len() as u64);
        }
        if drop_after.is_some() {
            return Err(FtpError::Lost("the fake connection dropped".into()));
        }
        out.flush().map_err(FtpError::Local)?;
        Ok(sent as u64)
    }
}
