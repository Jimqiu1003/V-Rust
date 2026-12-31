//! On-disk project contract. No UI, playback, worker scheduling or live IDs.
//! Keep the v1 keys at the root so older builds can still read new saves.
use super::{Entry, Path, PathBuf, Show, fs, storage::stem};
use crate::text::Lang;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::sync::Arc;

const FORMAT: &str = "V-Rust";
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const BOM: &[u8] = b"\xef\xbb\xbf";

pub(super) fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vrust"))
}

pub(crate) struct Identity {
    pub(super) name: String,
    pub(super) bound: Option<Binding>,
}

impl From<&str> for Identity {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            bound: None,
        }
    }
}

#[derive(Clone)]
pub(super) struct Binding {
    pub(super) path: PathBuf,
    // Preserve the exact bytes that were read, including optional v1 fields.
    // Ctrl+S must not silently overwrite a different editor's version.
    bytes: Arc<[u8]>,
}

impl Identity {
    fn on_disk(path: PathBuf, bytes: Vec<u8>) -> Self {
        Self {
            name: stem(&path),
            bound: Some(Binding {
                path,
                bytes: bytes.into(),
            }),
        }
    }
}

fn legacy_format() -> String {
    FORMAT.into()
}

#[derive(Deserialize)]
struct Header {
    #[serde(default = "legacy_format")]
    format: String,
    version: u64,
    #[serde(default)]
    relative_media: Vec<Option<PathBuf>>,
}

#[derive(Serialize)]
struct Document<'a> {
    format: &'static str,
    writer: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    relative_media: Vec<Option<PathBuf>>,
    #[serde(flatten)]
    show: &'a Show,
}

#[derive(Debug)]
pub(super) enum Problem {
    Access(io::Error),
    Size,
    WrongType,
    Version(u64),
    Invalid,
    Nested,
    Conflict,
    Recovery,
}

impl From<io::Error> for Problem {
    fn from(err: io::Error) -> Self {
        Self::Access(err)
    }
}

impl Problem {
    pub(super) fn message(&self, lang: Lang) -> String {
        use Problem::*;
        let zh = lang == Lang::Zh;
        match self {
            Access(e) if zh => format!("工程文件读写失败 · {e}"),
            Access(e) => format!("Project file I/O failed · {e}"),
            Size if zh => "工程文件超过 16 MiB 上限".into(),
            Size => "Project file exceeds 16 MiB".into(),
            WrongType if zh => "请选择 V-Rust 工程（.vrust）".into(),
            WrongType => "Choose a V-Rust project (.vrust)".into(),
            Version(n) if zh => format!("无法读取工程格式 v{n}，请检查软件版本"),
            Version(n) => format!("Unsupported project format v{n}. Check the app version"),
            Nested if zh => "工程内含 .vrust 素材引用，请单独打开被引用的工程".into(),
            Nested => "A project references another .vrust as media. Open the referenced project separately".into(),
            Invalid if zh => "工程内容不完整或无效，当前工程未替换".into(),
            Invalid => "Incomplete or invalid project. The current project was kept".into(),
            Recovery if zh => "自动恢复文件由 V-Rust 管理，请另存到其他位置".into(),
            Recovery => "V-Rust manages recovery files. Save to a different location".into(),
            Conflict if zh => "磁盘上的工程已更改或移走，请用“另存为”保存到新文件".into(),
            Conflict => "Project changed or moved on disk. Use Save As to create a new file".into(),
        }
    }
}

pub(super) fn read_limited(path: &Path) -> Result<Vec<u8>, Problem> {
    let source = fs::File::open(path)?;
    if source.metadata()?.len() > MAX_BYTES {
        return Err(Problem::Size);
    }
    let mut bytes = Vec::new();
    source.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Problem::Size);
    }
    Ok(bytes)
}

fn within_root(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path.as_os_str().to_string_lossy().contains(':')
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

pub(super) fn validate(show: &Show) -> Result<(), Problem> {
    if !show.valid()
        || show.inputs.len() > show.entries.len()
        || show
            .cues
            .iter()
            .filter_map(|cue| cue.source)
            .chain(show.hall.posters.iter().copied().flatten())
            .any(|i| i >= show.entries.len())
        || show
            .entries
            .iter()
            .any(|e| matches!(e, Entry::File(p) if p.as_os_str().is_empty()))
    {
        return Err(Problem::Invalid);
    }
    if show
        .entries
        .iter()
        .any(|e| matches!(e, Entry::File(p) if is_project(p)))
    {
        return Err(Problem::Nested);
    }
    Ok(())
}

pub(super) fn parse(bytes: &[u8], root: Option<&Path>) -> Result<Show, Problem> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Problem::Size);
    }
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let meta: Header = serde_json::from_slice(bytes).map_err(|_| Problem::Invalid)?;
    if meta.format != FORMAT {
        return Err(Problem::WrongType);
    }
    if meta.version != 1 {
        return Err(Problem::Version(meta.version));
    }
    let mut show: Show = serde_json::from_slice(bytes).map_err(|_| Problem::Invalid)?;
    validate(&show)?;
    if !meta.relative_media.is_empty() && meta.relative_media.len() != show.entries.len() {
        return Err(Problem::Invalid);
    }
    for (i, entry) in show.entries.iter_mut().enumerate() {
        let rel = meta.relative_media.get(i).and_then(Option::as_ref);
        if let Entry::File(path) = entry {
            if let Some(rel) = rel {
                if !within_root(rel) || !path.ends_with(rel) {
                    return Err(Problem::Invalid);
                }
                if let Some(root) = root {
                    let local = root.join(rel);
                    if local.is_file() || !path.is_file() {
                        *path = local;
                    }
                }
            } else if path.is_relative()
                && let Some(root) = root
            {
                *path = root.join(&*path);
            }
        } else if rel.is_some() {
            return Err(Problem::Invalid);
        }
    }
    Ok(show)
}

pub(super) fn open(path: PathBuf) -> Result<(Show, Identity), Problem> {
    if !is_project(&path) {
        return Err(Problem::WrongType);
    }
    let path = std::path::absolute(path)?;
    let bytes = read_limited(&path)?;
    let show = parse(&bytes, path.parent())?;
    let identity = if super::storage::is_recovery(&path) {
        Identity::from(stem(&path).as_str())
    } else {
        Identity::on_disk(path, bytes)
    };
    Ok((show, identity))
}

fn encode(path: &Path, show: &Show) -> Result<Vec<u8>, Problem> {
    validate(show)?;
    let root = path.parent().ok_or(Problem::WrongType)?;
    let canonical = root.canonicalize().ok();
    let mut relative_media: Vec<_> = show
        .entries
        .iter()
        .map(|entry| {
            let Entry::File(source) = entry else {
                return None;
            };
            let rel = source
                .strip_prefix(root)
                .ok()
                .or_else(|| source.strip_prefix(canonical.as_ref()?).ok())?;
            within_root(rel).then(|| rel.to_owned())
        })
        .collect();
    if relative_media.iter().all(Option::is_none) {
        relative_media.clear();
    }
    let data = Document {
        format: FORMAT,
        writer: env!("CARGO_PKG_VERSION"),
        relative_media,
        show,
    };
    let bytes = serde_json::to_vec(&data).map_err(|_| Problem::Invalid)?;
    // Reject a non-roundtrippable save before touching an existing file.
    if parse(&bytes, None)? != *show {
        return Err(Problem::Invalid);
    }
    Ok(bytes)
}

pub(super) fn save(
    path: PathBuf,
    show: &Show,
    from: Option<&Binding>,
) -> Result<Identity, Problem> {
    let mut path = std::path::absolute(path)?;
    let inferred = path.extension().is_none();
    if inferred {
        path.set_extension("vrust");
    }
    if !is_project(&path) {
        return Err(Problem::WrongType);
    }
    if super::storage::is_recovery(&path) {
        return Err(Problem::Recovery);
    }
    // Explicit destinations have the native dialog's overwrite prompt.
    // Appending an extension ourselves must never grant overwrite rights.
    let create_only = inferred || !path.try_exists()?;
    let bytes = encode(&path, show)?;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(Problem::WrongType)?)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    if let Some(prior) = from {
        let same_target = prior.path == path
            || prior
                .path
                .as_os_str()
                .eq_ignore_ascii_case(path.as_os_str())
            || matches!((prior.path.canonicalize(),path.canonicalize()),(Ok(a),Ok(b)) if a == b);
        if same_target
            && !read_limited(&path).is_ok_and(|bytes| bytes.as_slice() == prior.bytes.as_ref())
        {
            return Err(Problem::Conflict);
        }
    }
    if create_only {
        file.persist_noclobber(&path)
            .map_err(|e| match e.error.kind() {
                io::ErrorKind::AlreadyExists => Problem::Conflict,
                _ => Problem::Access(e.error),
            })?;
    } else {
        file.persist(&path).map_err(|e| e.error)?;
    }
    Ok(Identity::on_disk(path, bytes))
}
