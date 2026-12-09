//! File operations used by the right-hand explorer. Destructive operations are
//! gated by the UI; trash is persisted under XDG_DATA_HOME.
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub original: Option<PathBuf>,
    pub line: Option<usize>,
}

fn hidden_name(path: &Path) -> bool {
    path.file_name().and_then(|s| s.to_str()).map(|s| s.starts_with('.')).unwrap_or(false)
}

pub fn directory(path: &Path, filter: &str) -> io::Result<Vec<Entry>> {
    let mut list = Vec::new();
    if let Some(parent) = path.parent() {
        if parent != path {
            list.push(Entry { name: "..".into(), path: parent.into(), is_dir: true, original: None, line: None });
        }
    }
    let mut normal = Vec::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        let p = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if !filter.is_empty() && !name.to_lowercase().contains(&filter.to_lowercase()) { continue; }
        let typ = item.file_type()?;
        normal.push(Entry { name, path: p, is_dir: typ.is_dir(), original: None, line: None });
        if normal.len() >= 4000 { break; }
    }
    normal.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    list.extend(normal);
    Ok(list)
}

fn data_home() -> PathBuf {
    if let Some(p) = std::env::var_os("XDG_DATA_HOME") { return PathBuf::from(p).join("epoxite"); }
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
        .join(".local/share/epoxite")
}
fn trash_files() -> PathBuf { data_home().join("trash/files") }
fn trash_meta() -> PathBuf { data_home().join("trash/info") }

pub fn trash_entries() -> io::Result<Vec<Entry>> {
    let root = trash_files();
    if !root.exists() { return Ok(Vec::new()); }
    let mut out = Vec::new();
    for item in fs::read_dir(&root)? {
        let item = item?;
        let path = item.path();
        let key = item.file_name().to_string_lossy().to_string();
        let origin = fs::read_to_string(trash_meta().join(format!("{key}.path")))
            .ok().map(|s| PathBuf::from(s.trim_end_matches('\n')));
        let shown = origin.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| key.clone());
        out.push(Entry { name: shown, is_dir: item.file_type()?.is_dir(), path, original: origin, line: None });
        if out.len() >= 4000 { break; }
    }
    out.sort_by(|a,b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

fn remove(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

fn copy_recursive(src: &Path, dest: &Path, depth: usize) -> io::Result<()> {
    if depth > 64 { return Err(io::Error::other("directory nesting too deep")); }
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        #[cfg(unix)] {
            std::os::unix::fs::symlink(fs::read_link(src)?, dest)?;
            return Ok(());
        }
        #[cfg(not(unix))] { return Err(io::Error::other("symlink copies are unsupported on this platform")); }
    }
    if meta.is_dir() {
        fs::create_dir(dest)?;
        for item in fs::read_dir(src)? {
            let item = item?;
            copy_recursive(&item.path(), &dest.join(item.file_name()), depth + 1)?;
        }
    } else {
        fs::copy(src, dest)?;
    }
    Ok(())
}

fn move_between_devices(src: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            // Cross-device move. Never delete original unless copy completed.
            if let Err(copy_error) = copy_recursive(src, dest, 0) {
                let _ = remove(dest);
                return Err(copy_error);
            }
            remove(src)
        }
        Err(e) => Err(e),
    }
}

pub fn send_to_trash(path: &Path) -> io::Result<()> {
    if path.file_name().is_none() || path.parent().is_none() || path == Path::new("/") {
        return Err(io::Error::other("refusing to trash filesystem root"));
    }
    let origin = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir()?.join(path) };
    fs::create_dir_all(trash_files())?;
    fs::create_dir_all(trash_meta())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let key = format!("{}-{}", now, std::process::id());
    let dest = trash_files().join(&key);
    let meta = trash_meta().join(format!("{key}.path"));
    let mut f = File::create_new(&meta)?;
    writeln!(f, "{}", origin.display())?;
    if let Err(e) = move_between_devices(path, &dest) { let _ = fs::remove_file(meta); return Err(e); }
    Ok(())
}

pub fn restore_from_trash(item: &Entry) -> io::Result<()> {
    let Some(origin) = item.original.as_ref() else { return Err(io::Error::other("trash entry has no original path")); };
    if fs::symlink_metadata(origin).is_ok() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "original path already exists")); }
    let Some(parent) = origin.parent() else { return Err(io::Error::other("invalid restore location")); };
    fs::create_dir_all(parent)?;
    move_between_devices(&item.path, origin)?;
    if let Some(key) = item.path.file_name() { let _ = fs::remove_file(trash_meta().join(format!("{}.path", key.to_string_lossy()))); }
    Ok(())
}

pub fn delete_permanently(item: &Entry, in_trash: bool) -> io::Result<()> {
    remove(&item.path)?;
    if in_trash {
        if let Some(key) = item.path.file_name() { let _ = fs::remove_file(trash_meta().join(format!("{}.path", key.to_string_lossy()))); }
    }
    Ok(())
}

fn unused_path(base: PathBuf) -> PathBuf {
    if fs::symlink_metadata(&base).is_err() { return base; }
    let parent = base.parent().unwrap_or(Path::new("."));
    let stem = base.file_stem().and_then(|v| v.to_str()).unwrap_or("item");
    let extension = base.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    for i in 1..10000 {
        let p = parent.join(format!("{}-copy-{}{}", stem, i, extension));
        if fs::symlink_metadata(&p).is_err() { return p; }
    }
    parent.join(format!("{}-copy-{}{}", stem, std::process::id(), extension))
}

pub fn paste_file(src: &Path, directory: &Path) -> io::Result<PathBuf> {
    if !directory.is_dir() { return Err(io::Error::other("paste target is not a directory")); }
    let name = src.file_name().ok_or_else(|| io::Error::other("source has no file name"))?;
    let target = unused_path(directory.join(name));
    if src.is_dir() && directory.starts_with(src) { return Err(io::Error::other("cannot copy folder into itself")); }
    if let Err(e) = copy_recursive(src, &target, 0) {
        if target.exists() { let _ = remove(&target); }
        return Err(e);
    }
    Ok(target)
}

pub fn search_code(root: &Path, query: &str) -> Vec<Entry> {
    if query.is_empty() { return Vec::new(); }
    let mut results = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0usize)];
    let mut count = 0;
    while let Some((dir, depth)) = dirs.pop() {
        if depth > 12 || count >= 2500 || results.len() >= 200 { break; }
        let Ok(items) = fs::read_dir(dir) else { continue; };
        for item in items.flatten() {
            count += 1;
            if count > 2500 || results.len() >= 200 { break; }
            let p = item.path();
            let Ok(t) = item.file_type() else { continue; };
            if t.is_symlink() { continue; }
            if t.is_dir() {
                let name = item.file_name().to_string_lossy().to_string();
                if depth < 12 && !matches!(name.as_str(), ".git" | "target" | ".epoxite" | "node_modules" | "vendor") {
                    dirs.push((p, depth + 1));
                }
                continue;
            }
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "go" | "zig" |
                "swift" | "s" | "asm" | "txt" | "toml" | "md" | "json" | "js" | "ts" | "java") { continue; }
            let Ok(meta) = item.metadata() else { continue; };
            if meta.len() > 1024 * 1024 { continue; }
            let Ok(mut f) = File::open(&p) else { continue; };
            let mut s = String::new();
            if f.read_to_string(&mut s).is_err() { continue; }
            for (i, line) in s.lines().enumerate() {
                if line.to_lowercase().contains(&query.to_lowercase()) {
                    results.push(Entry {
                        name: format!("{}:{} {}", p.file_name().and_then(|v| v.to_str()).unwrap_or("file"), i + 1,
                            line.trim().chars().take(50).collect::<String>()),
                        path: p.clone(), is_dir: false, original: None, line: Some(i),
                    });
                    if results.len() >= 200 { break; }
                }
            }
        }
    }
    results
}

pub fn is_hidden(path: &Path) -> bool { hidden_name(path) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_sorted_folders_first() {
        let root = std::env::temp_dir().join(format!("epoxite-fs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("zzz")).unwrap();
        fs::write(root.join("aaa.rs"), "fn hello() {}").unwrap();
        let entries = directory(&root, "").unwrap();
        assert_eq!(entries.iter().filter(|e| e.name != "..").next().unwrap().name, "zzz");
        assert_eq!(search_code(&root, "hello").len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
