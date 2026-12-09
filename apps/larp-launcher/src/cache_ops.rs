//! Live cache size scanning and guarded cache cleanup operations (`data/` and root are protected).

use std::{env, fs, path::{Component, Path, PathBuf, Prefix}};
use anyhow::{Context, Result, bail};
use walkdir::WalkDir;
use crate::paths::decode_text;

const PIPELINE_HISTORY_FILES: &[&str] = &["drawn-pipelines.txt", "quad-pipelines.txt", "created-pipelines.bin", "created-shaders.bin", "warm-bad.txt"];

#[derive(Clone, Debug, Default)]
pub struct CacheStats {
    pub total_bytes: u64, pub total_files: usize, pub shaders_bytes: u64, pub shaders_files: usize,
    pub pipelines_bytes: u64, pub pipelines_files: usize, pub drawn_pipelines_count: usize, pub drawn_pipelines_exists: bool,
    pub other_bytes: u64, pub other_files: usize, pub custom_pipeline_dir: Option<PathBuf>,
}
#[derive(Clone, Debug, Default)]
pub struct ClearReport { pub files_removed: usize, pub bytes_freed: u64, pub summary: String }

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0; const MB: f64 = KB * 1024.0; const GB: f64 = MB * 1024.0;
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if (b as f64) < MB => format!("{:.1} KB", b as f64 / KB),
        b if (b as f64) < GB => format!("{:.1} MB", b as f64 / MB),
        b => format!("{:.2} GB", b as f64 / GB),
    }
}

fn strip_verbatim(text: &str) -> String {
    if let Some(r) = text.strip_prefix(r"\\?\UNC\") { format!(r"\\{r}") } else { text.strip_prefix(r"\\?\").unwrap_or(text).to_owned() }
}
fn normalize_path(path: &Path) -> PathBuf {
    let cleaned = strip_verbatim(&fs::canonicalize(path).or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy());
    #[cfg(windows)] { PathBuf::from(cleaned.to_ascii_lowercase()) }
    #[cfg(not(windows))] { PathBuf::from(cleaned) }
}
fn is_same_or_inside(candidate: &Path, base: &Path) -> bool { let (c, b) = (normalize_path(candidate), normalize_path(base)); c == b || c.starts_with(&b) }
fn is_symlink(path: &Path) -> bool { fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) }

fn reject_unsafe_path_syntax(target: &Path) -> Result<()> {
    let raw = target.to_string_lossy();
    if raw.trim().is_empty() { bail!("refusing to clear an empty directory path"); }
    if !target.is_absolute() { bail!("refusing relative path '{}': must be absolute inside Larp\\cache", target.display()); }
    let after_drive = if raw.len() >= 2 && raw.as_bytes()[1] == b':' { &raw[2..] } else { raw.as_ref() };
    if after_drive.contains(':') { bail!("refusing path '{}' with alternate data stream colon", target.display()); }
    for comp in target.components() {
        match comp {
            Component::ParentDir => bail!("refusing path '{}' containing '..' traversal", target.display()),
            Component::Prefix(p) if matches!(p.kind(), Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) | Prefix::DeviceNS(_)) => bail!("refusing UNC/device path '{}'", target.display()),
            _ => {}
        }
    }
    Ok(())
}
fn canonicalize_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) { return PathBuf::from(strip_verbatim(&c.to_string_lossy())); }
    let (mut tail, mut cur) = (Vec::new(), path.to_path_buf());
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        if !cur.pop() { break; }
        if let Ok(c) = fs::canonicalize(&cur) {
            let mut res = PathBuf::from(strip_verbatim(&c.to_string_lossy()));
            for part in tail.iter().rev() { res.push(part); }
            return res;
        }
    }
    PathBuf::from(strip_verbatim(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy()))
}
fn ensure_not_system_or_profile_root(resolved: &Path) -> Result<()> {
    let norm = normalize_path(resolved);
    if norm.parent().is_none() { bail!("refusing to clear filesystem root {}", resolved.display()); }
    let mut blocked = Vec::new();
    #[cfg(windows)] for d in [r"C:\Windows", r"C:\Program Files", r"C:\Program Files (x86)", r"C:\ProgramData", r"C:\Users"] { blocked.push(normalize_path(Path::new(d))); }
    for v in ["WINDIR", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOME"] {
        if let Ok(val) = env::var(v) && !val.trim().is_empty() { blocked.push(normalize_path(Path::new(&val))); }
    }
    let temp_root = normalize_path(&env::temp_dir());
    let in_os_temp = norm.starts_with(&temp_root) && norm != temp_root;
    for f in blocked { if norm == f || f.starts_with(&norm) || (!in_os_temp && norm.starts_with(&f)) { bail!("refusing protected system or user-profile directory {}", resolved.display()); } }
    Ok(())
}
fn ensure_safe_delete_target(target: &Path, root: &Path, data_dir: &Path) -> Result<()> {
    if target.as_os_str().is_empty() { bail!("refusing to clear an empty directory path"); }
    if is_symlink(target) { bail!("refusing to clear symlink target {}", target.display()); }
    let resolved = canonicalize_with_existing_ancestor(target);
    ensure_not_system_or_profile_root(&resolved)?;
    let (nt, nr, nd) = (normalize_path(&resolved), normalize_path(root), normalize_path(data_dir));
    if nt == nr || nr.starts_with(&nt) { bail!("refusing to clear {} because it is or contains the Larp root folder", resolved.display()); }
    if nt == nd || nt.starts_with(&nd) || nd.starts_with(&nt) { bail!("refusing to clear {} because it overlaps protected data/", resolved.display()); }
    Ok(())
}
pub fn resolve_safe_custom_pipeline_dir(custom: &Path, root: &Path, cache_dir: &Path, data_dir: &Path) -> Result<PathBuf> {
    reject_unsafe_path_syntax(custom)?;
    if is_symlink(custom) { bail!("refusing symlink custom pipeline_cache_dir '{}'", custom.display()); }
    let resolved_custom = canonicalize_with_existing_ancestor(custom);
    ensure_safe_delete_target(&resolved_custom, root, data_dir)?;
    let resolved_cache = canonicalize_with_existing_ancestor(cache_dir);
    let (nc, ncache) = (normalize_path(&resolved_custom), normalize_path(&resolved_cache));
    if nc == ncache || !nc.starts_with(&ncache) { bail!("refusing custom pipeline_cache_dir '{}' outside {}", resolved_custom.display(), resolved_cache.display()); }
    Ok(resolved_custom)
}
pub fn preview_rebuild_targets(root: &Path, cache_dir: &Path, data_dir: &Path, custom_pipeline_dir: Option<&Path>) -> (Vec<PathBuf>, Option<String>) {
    let (mut paths, mut warning) = (vec![canonicalize_with_existing_ancestor(cache_dir)], None);
    if let Some(custom) = custom_pipeline_dir {
        match resolve_safe_custom_pipeline_dir(custom, root, cache_dir, data_dir) {
            Ok(rc) if normalize_path(&rc) != normalize_path(&paths[0]) => paths.push(rc),
            Ok(_) => {}
            Err(err) => warning = Some(format!("Configured pipeline_cache_dir rejected (will NOT be touched): {err}")),
        }
    }
    (paths, warning)
}

fn count_drawn_pipelines(path: &Path) -> Option<usize> { Some(decode_text(&path.is_file().then(|| fs::read(path).ok())??).lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])).count()) }
fn walk_files(dir: &Path) -> impl Iterator<Item = walkdir::DirEntry> { WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file()) }

pub fn scan_cache_stats(cache_dir: &Path, custom_pipeline_dir: Option<&Path>) -> CacheStats {
    let mut s = CacheStats { custom_pipeline_dir: custom_pipeline_dir.map(Path::to_path_buf), ..Default::default() };
    if cache_dir.is_dir() {
        for e in walk_files(cache_dir) {
            let len = e.metadata().map_or(0, |m| m.len());
            let first = e.path().strip_prefix(cache_dir).unwrap_or(e.path()).components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
            let (b, f) = if first.eq_ignore_ascii_case("shaders") { (&mut s.shaders_bytes, &mut s.shaders_files) }
                else if first.eq_ignore_ascii_case("pipelines") { (&mut s.pipelines_bytes, &mut s.pipelines_files) }
                else { (&mut s.other_bytes, &mut s.other_files) };
            *b = b.saturating_add(len); *f += 1; s.total_bytes = s.total_bytes.saturating_add(len); s.total_files += 1;
        }
    }
    if let Some(custom) = custom_pipeline_dir.filter(|c| c.is_dir() && !is_same_or_inside(c, cache_dir)) {
        for e in walk_files(custom) {
            let len = e.metadata().map_or(0, |m| m.len());
            s.pipelines_bytes = s.pipelines_bytes.saturating_add(len); s.pipelines_files += 1; s.total_bytes = s.total_bytes.saturating_add(len); s.total_files += 1;
        }
    }
    if let Some(count) = custom_pipeline_dir.and_then(|d| count_drawn_pipelines(&d.join("drawn-pipelines.txt"))).or_else(|| count_drawn_pipelines(&cache_dir.join("pipelines/drawn-pipelines.txt"))) {
        s.drawn_pipelines_exists = true; s.drawn_pipelines_count = count;
    }
    s
}
fn wipe_directory_contents(dir: &Path) -> Result<(usize, u64)> {
    if !dir.exists() { return Ok((0, 0)); }
    let (files, bytes) = walk_files(dir).fold((0usize, 0u64), |(f, b), e| (f + 1, b.saturating_add(e.metadata().map_or(0, |m| m.len()))));
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read directory {}", dir.display()))? {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type()?.is_dir() { fs::remove_dir_all(&p).with_context(|| format!("failed to remove directory {}", p.display()))?; }
        else { fs::remove_file(&p).with_context(|| format!("failed to remove file {}", p.display()))?; }
    }
    Ok((files, bytes))
}
pub fn rebuild_all_shaders(root: &Path, cache_dir: &Path, data_dir: &Path, custom_pipeline_dir: Option<&Path>) -> Result<ClearReport> {
    ensure_safe_delete_target(cache_dir, root, data_dir)?;
    let custom = custom_pipeline_dir.map(|c| resolve_safe_custom_pipeline_dir(c, root, cache_dir, data_dir)).transpose()?;
    let (mut files_removed, mut bytes_freed) = wipe_directory_contents(cache_dir)?;
    if let Some(ref c) = custom && !is_same_or_inside(c, cache_dir) {
        let (cf, cb) = wipe_directory_contents(c)?; files_removed += cf; bytes_freed = bytes_freed.saturating_add(cb);
    }
    Ok(ClearReport { files_removed, bytes_freed, summary: format!("Cleared {files_removed} files ({}) from shader & pipeline cache. Your data/ saves and settings.ini were untouched.", format_bytes(bytes_freed)) })
}
pub fn clear_pipeline_history_only(root: &Path, cache_dir: &Path, data_dir: &Path, custom_pipeline_dir: Option<&Path>) -> Result<ClearReport> {
    let default_pipelines = cache_dir.join("pipelines");
    ensure_safe_delete_target(&default_pipelines, root, data_dir)?;
    let mut targets = vec![default_pipelines.clone()];
    if let Some(custom) = custom_pipeline_dir {
        let validated = resolve_safe_custom_pipeline_dir(custom, root, cache_dir, data_dir)?;
        if normalize_path(&validated) != normalize_path(&default_pipelines) { targets.push(validated); }
    }
    let (mut files_removed, mut bytes_freed, mut removed_names) = (0usize, 0u64, Vec::new());
    for dir in targets.into_iter().filter(|d| d.is_dir()) {
        for &name in PIPELINE_HISTORY_FILES {
            let p = dir.join(name);
            let Ok(meta) = fs::symlink_metadata(&p) else { continue; };
            if !meta.file_type().is_file() { continue; }
            fs::remove_file(&p).with_context(|| format!("failed to remove {}", p.display()))?;
            files_removed += 1; bytes_freed = bytes_freed.saturating_add(meta.len());
            if !removed_names.contains(&name) { removed_names.push(name); }
        }
    }
    let summary = if files_removed == 0 { "No pipeline history files were present; translated shaders and PSO blobs were preserved.".to_owned() }
        else { format!("Removed {files_removed} history file(s) ({}: {}). Translated shaders and PSO blobs were preserved.", removed_names.join(", "), format_bytes(bytes_freed)) };
    Ok(ClearReport { files_removed, bytes_freed, summary })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_temp_dir;

    fn make_ws(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = test_temp_dir(&format!("cache-{tag}"));
        let (cache, data) = (root.join("cache"), root.join("data"));
        fs::create_dir_all(&cache).unwrap(); fs::create_dir_all(&data).unwrap();
        (root, cache, data)
    }
    #[test] fn format_bytes_formats_all_units() {
        assert_eq!((format_bytes(512), format_bytes(2048), format_bytes(5 * 1024 * 1024), format_bytes(2 * 1024 * 1024 * 1024)), ("512 B".into(), "2.0 KB".into(), "5.0 MB".into(), "2.00 GB".into()));
    }
    #[test] fn rebuild_all_shaders_strictly_protects_data_and_root() {
        let (root, cache, data) = make_ws("protect");
        fs::create_dir_all(data.join("7952987A/saves")).unwrap(); fs::write(data.join("7952987A/settings.ini"), "keep me").unwrap();
        for (c, custom) in [(&root, None), (&data, None), (&data.join("7952987A"), None), (&cache, Some(data.join("7952987A")))] { assert!(rebuild_all_shaders(&root, c, &data, custom.as_deref()).is_err()); }
        assert!(data.join("7952987A/settings.ini").is_file());
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn history_only_clear_preserves_shaders_and_pso_blobs() {
        let (root, cache, data) = make_ws("history");
        let (shaders, pipelines) = (cache.join("shaders"), cache.join("pipelines"));
        let blobs = pipelines.join("blobs-windows-v1-nvidia-572-plain");
        fs::create_dir_all(&shaders).unwrap(); fs::create_dir_all(&blobs).unwrap();
        for (p, bytes) in [
            (shaders.join("abc123.dxil"), vec![1u8; 4096]), (blobs.join("pso_001.blob"), vec![2u8; 8192]), (blobs.join("warm-manifest-v1.bin"), vec![3u8; 256]),
            (pipelines.join("drawn-pipelines.txt"), b"# comment\nhash1\nhash2\nhash3\n".to_vec()), (pipelines.join("quad-pipelines.txt"), b"q1\n".to_vec()),
            (pipelines.join("created-pipelines.bin"), b"cp".to_vec()), (pipelines.join("created-shaders.bin"), b"cs".to_vec()),
            (pipelines.join("warm-bad.txt"), b"wb".to_vec()), (data.join("save.dat"), b"precious".to_vec()),
        ] { fs::write(p, bytes).unwrap(); }
        let s = scan_cache_stats(&cache, None);
        assert_eq!((s.shaders_files, s.shaders_bytes, s.drawn_pipelines_exists, s.drawn_pipelines_count, s.pipelines_files), (1, 4096, true, 3, 7));
        assert_eq!(clear_pipeline_history_only(&root, &cache, &data, None).unwrap().files_removed, 5);
        for name in PIPELINE_HISTORY_FILES { assert!(!pipelines.join(name).exists(), "{name} should be removed"); }
        assert!(shaders.join("abc123.dxil").is_file() && blobs.join("pso_001.blob").is_file() && blobs.join("warm-manifest-v1.bin").is_file() && data.join("save.dat").is_file());
        assert_eq!(rebuild_all_shaders(&root, &cache, &data, None).unwrap().files_removed, 3);
        assert!(!shaders.join("abc123.dxil").exists() && !blobs.join("pso_001.blob").exists() && data.join("save.dat").is_file());
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn rejects_external_relative_unc_and_system_pipeline_cache_dirs() {
        let (root, cache, data) = make_ws("sec-guard");
        let outside = root.join("outside_docs");
        fs::create_dir_all(&outside).unwrap(); fs::write(outside.join("important.txt"), b"keep").unwrap();
        for bad in [PathBuf::from(r"C:\Windows"), PathBuf::from(r"..\outside_docs"), cache.join("../outside_docs"), PathBuf::from(r"\\server\share\cache"), cache.join("pipelines:stream")] {
            assert!(rebuild_all_shaders(&root, &cache, &data, Some(&bad)).is_err());
        }
        if let Ok(profile) = env::var("USERPROFILE") { assert!(rebuild_all_shaders(&root, &cache, &data, Some(Path::new(&profile))).is_err()); }
        assert!(outside.join("important.txt").is_file());
        let valid = cache.join("custom_pipelines");
        fs::create_dir_all(&valid).unwrap(); fs::write(valid.join("pso.blob"), b"1234").unwrap();
        assert_eq!(rebuild_all_shaders(&root, &cache, &data, Some(&valid)).unwrap().files_removed, 1);
        assert!(!valid.join("pso.blob").exists());
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn history_only_clear_rejects_external_and_protected_dirs() {
        let (root, cache, data) = make_ws("hist-sec");
        let outside = root.join("outside_history");
        fs::create_dir_all(cache.join("pipelines")).unwrap(); fs::create_dir_all(&outside).unwrap();
        let outside_hist = outside.join("drawn-pipelines.txt");
        fs::write(&outside_hist, b"keep-me").unwrap();
        assert!(clear_pipeline_history_only(&root, &cache, &data, Some(&outside)).is_err() && outside_hist.is_file());
        assert!(clear_pipeline_history_only(&root, &cache, &data, Some(Path::new(r"C:\Windows\Temp\larp_test_foo"))).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
