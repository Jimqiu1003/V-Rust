//! Persistent storage is independent of the current UI session. Opening a
//! recovery copy and rotating it must agree on which generations are valid.
use super::document;
use super::{Console, Context, Duration, Event, Instant, L, Path, PathBuf, Show, fs, jobs::Disk};

const RECOVERY_NAMES: [&str; 3] = ["autosave.vrust", "autosave.1.vrust", "autosave.2.vrust"];

pub(super) fn stem(path: &std::path::Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Per-user directory for recovery data that must outlive the current save.
pub(super) fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("V-Rust"))
}

pub(super) fn is_recovery(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    if !RECOVERY_NAMES
        .iter()
        .any(|slot| name.eq_ignore_ascii_case(*slot))
    {
        return false;
    }
    let (Some(parent), Some(dir)) = (path.parent(), data_dir()) else {
        return false;
    };
    parent.as_os_str().eq_ignore_ascii_case(dir.as_os_str())
        || matches!((parent.canonicalize(), dir.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Replace `path` without ever leaving a half-written session file behind.
pub(super) fn write_atomic(path: &Path, show: &Show) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(show).map_err(std::io::Error::other)?;
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))?;
    std::io::Write::write_all(&mut temp, &bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn read_recovery(
    dir: &Path,
    lang: crate::text::Lang,
) -> Result<(PathBuf, Show), String> {
    let mut failure = None;
    for name in RECOVERY_NAMES {
        let path = dir.join(name);
        match document::read_limited(&path) {
            Ok(bytes) => {
                if let Some(show) = Show::decode(&bytes) {
                    return Ok((path, show));
                }
                failure.get_or_insert_with(|| {
                    crate::text::pj_recovery_invalid(lang, crate::text::pj_broken(lang))
                });
            }
            Err(document::Problem::Access(err)) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                failure.get_or_insert_with(|| crate::text::pj_recovery_unreadable(lang).into());
            }
        }
    }
    Err(failure.unwrap_or_else(|| crate::text::pj_no_recovery(lang).into()))
}

pub(super) fn rotate(dir: &std::path::Path, show: &Show) -> std::io::Result<()> {
    document::validate(show).map_err(|_| std::io::ErrorKind::InvalidData)?;
    fs::create_dir_all(dir)?;
    // Collect before writing. A truncated newest copy must not evict
    // either of its still readable predecessors.
    let mut previous = Vec::new();
    for (i, name) in RECOVERY_NAMES.iter().enumerate() {
        let bytes = match document::read_limited(&dir.join(name)) {
            Ok(data) => data,
            Err(document::Problem::Access(err)) if err.kind() != std::io::ErrorKind::NotFound => {
                return Err(err);
            }
            Err(_) => continue,
        };
        if let Some(old) = Show::decode(&bytes) {
            if i == 0 && &old == show {
                return Ok(());
            }
            if &old != show && !previous.contains(&old) {
                previous.push(old);
            }
            if previous.len() == 2 {
                break;
            }
        }
    }
    for (i, snapshot) in previous.iter().enumerate().rev() {
        write_atomic(&dir.join(format!("autosave.{}.vrust", i + 1)), snapshot)?;
    }
    write_atomic(&dir.join("autosave.vrust"), show)
}
pub(super) fn archive_one(
    dir: &std::path::Path,
    src: &std::path::Path,
) -> std::io::Result<PathBuf> {
    let mut input = fs::File::open(src)?;
    let name = src.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    for i in 0..10000 {
        let dest = if i == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{i}-{}", name.to_string_lossy()))
        };
        let mut file = match fs::File::create_new(&dest) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        if let Err(e) = std::io::copy(&mut input, &mut file).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&dest);
            return Err(e);
        }
        return Ok(dest);
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}
impl Console {
    /// Drop a recovery copy every 20 s. It never touches the operator's save.
    pub fn autosave(&mut self) {
        if self.project.auto_at.elapsed() < Duration::from_secs(20) {
            return;
        }
        self.project.auto_at = Instant::now();
        if self.smoke
            || self.jobs.busy > 0
            || !self.project.dirty
            || self.catalog.loaded().iter().all(|s| s.id < 5) && self.sheet.cues.is_empty()
        {
            return;
        }
        if self
            .jobs
            .disk
            .try_send(Disk::Save(
                Box::new(self.snapshot()),
                self.jobs.send.clone(),
            ))
            .is_err()
        {
            self.jobs.recovery_status = crate::text::tr("恢复队列忙", "Backup queue busy").into();
        }
    }
    /// Validate the recovery generations on the existing disk worker. The
    /// initial console frame must never wait for session file parsing.
    pub(crate) fn check_recovery(&self, ctx: &Context) {
        let _ = self.jobs.disk.try_send(Disk::CheckRecovery {
            events: self.jobs.send.clone(),
            ctx: ctx.clone(),
            initial_note: self.note.clone(),
        });
    }

    /// Recovery copy from a previous session, if one is readable.
    pub fn recovery_path() -> Option<PathBuf> {
        read_recovery(&data_dir()?, L).ok().map(|(path, _)| path)
    }

    /// Append one line to the session log so on-site failures stay diagnosable.
    pub fn log(&self, msg: &str) {
        let _ = self.jobs.disk.try_send(Disk::Log(msg.into()));
    }
    pub(super) fn write_log(msg: &str) {
        let Some(dir) = data_dir() else { return };
        let _ = fs::create_dir_all(&dir);
        let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("session.log"))
        else {
            return;
        };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::io::Write::write_all(&mut file, format!("{secs} {msg}\n").as_bytes());
    }

    pub fn save(&mut self, ctx: &Context) {
        self.start_save(ctx, false);
    }

    pub fn save_as(&mut self, ctx: &Context) {
        self.start_save(ctx, true);
    }

    fn start_save(&mut self, ctx: &Context, ask: bool) {
        let lang = self.prefs.lang;
        if self.jobs.busy != 0 || self.project.saving.is_some() {
            self.note = crate::text::tr(
                "请等待素材导入或工程保存完成",
                "Wait for imports or the current save to finish",
            )
            .into();
            return;
        }
        let show = self.snapshot();
        let name = self.project.name.clone();
        let prior = self.project.binding.clone();
        self.project.cancel_open();
        let sequence = self.project.next_save();
        self.project.saving = Some(sequence);
        self.jobs.run(ctx, move || {
            let path = if let Some(binding) = prior.as_ref().filter(|_| !ask) {
                binding.path.clone()
            } else {
                let mut dialog = rfd::FileDialog::new()
                    .set_file_name(format!("{name}.vrust"))
                    .add_filter("V-Rust", &["vrust"]);
                if let Some(dir) = prior.as_ref().and_then(|b| b.path.parent()) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.save_file() else {
                    return Some(Event::SaveAborted(sequence, None));
                };
                if path.extension().is_some() && !document::is_project(&path) {
                    return Some(Event::SaveAborted(
                        sequence,
                        Some(crate::text::pj_need_suffix(lang).into()),
                    ));
                }
                path
            };
            Some(match document::save(path, &show, prior.as_ref()) {
                Ok(target) => Event::Saved(sequence, target, Box::new(show)),
                Err(reason) => Event::SaveAborted(
                    sequence,
                    Some(crate::text::pj_save_failed(lang, &reason.message(lang))),
                ),
            })
        })
    }
}
