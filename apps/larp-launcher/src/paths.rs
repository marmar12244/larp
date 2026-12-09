//! Path detection, text decoding, `game-dir.txt` persistence, and per-title `settings.ini` discovery.

use std::{env, fs, path::{Path, PathBuf}};
use anyhow::{Context, Result};

pub const DEFAULT_TITLE_ID: &str = "7952987A";

pub fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |r: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&r.chunks_exact(2).map(|p| f([p[0], p[1]])).collect::<Vec<_>>());
    if let Some(r) = bytes.strip_prefix(&[0xFF, 0xFE]) { return utf16(r, u16::from_le_bytes); }
    if let Some(r) = bytes.strip_prefix(&[0xFE, 0xFF]) { return utf16(r, u16::from_be_bytes); }
    if let Some(r) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) { return String::from_utf8_lossy(r).into_owned(); }
    String::from_utf8_lossy(bytes).trim_start_matches('\u{FEFF}').to_owned()
}
pub(crate) fn atomic_write(path: &Path, tmp_ext: &str, bytes: &[u8]) -> Result<()> {
    if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) { fs::create_dir_all(p).with_context(|| format!("failed to create directory {}", p.display()))?; }
    let tmp = path.with_extension(tmp_ext);
    fs::write(&tmp, bytes).with_context(|| format!("failed to write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| { let _ = fs::remove_file(&tmp); format!("failed to replace {} from {}", path.display(), tmp.display()) })
}
pub(crate) fn parse_ini_entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) { return None; }
    let (k, rest) = t.split_once('=')?;
    Some((k.trim(), rest.split([';', '#']).next().unwrap_or("").trim()))
}
pub(crate) fn format_ini_line(original: &str, key: &str, value: &str) -> String {
    match original.split_once('=').and_then(|(_, r)| Some(r[r.find([';', '#'])?..].trim_end())) {
        Some(c) => format!("{key} = {value} {c}"),
        None => format!("{key} = {value}"),
    }
}

#[derive(Clone, Debug)]
pub struct LarpPaths {
    pub root: PathBuf, pub bin_dir: PathBuf, pub launch_ps1: PathBuf, pub larp_exe: PathBuf,
    pub options_ini: PathBuf, pub game_dir_txt: PathBuf, pub cache_dir: PathBuf, pub data_dir: PathBuf, pub logs_dir: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameDirStatus { Valid { has_ttdb_graphics: bool }, MissingGameExe, NotFound, Unset }
#[derive(Clone, Debug)]
pub struct TitleSettingsFile { pub title_id: String, pub path: PathBuf, pub exists: bool }

fn looks_like_larp_root(dir: &Path) -> bool { ["bin/launch.ps1", "bin/larp.exe", "options.ini", "game-dir.txt", "series-s.cmd", "series-x.cmd"].iter().any(|m| dir.join(m).is_file()) }
fn is_bin_subdir(dir: &Path) -> bool { dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("bin")) && (dir.join("larp.exe").is_file() || dir.join("launch.ps1").is_file()) }
fn trim_trailing_sep(s: &str) -> &str { if (s.len() <= 3 && s.as_bytes().get(1) == Some(&b':')) || s == "/" || s == "\\" { s } else { s.trim_end_matches(['\\', '/']) } }

impl LarpPaths {
    pub fn from_root(root: PathBuf) -> Self {
        let bin_dir = root.join("bin");
        let larp_exe = if bin_dir.join("larp.exe").is_file() || !root.join("larp.exe").is_file() { bin_dir.join("larp.exe") } else { root.join("larp.exe") };
        Self { launch_ps1: bin_dir.join("launch.ps1"), options_ini: root.join("options.ini"), game_dir_txt: root.join("game-dir.txt"), cache_dir: root.join("cache"), data_dir: root.join("data"), logs_dir: root.join("logs"), root, bin_dir, larp_exe }
    }
    pub fn detect() -> Self {
        let root = match (env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)), env::current_dir().ok()) {
            (Some(ed), _) if looks_like_larp_root(&ed) => ed,
            (Some(ed), _) if is_bin_subdir(&ed) => ed.parent().map(Path::to_path_buf).unwrap_or(ed),
            (Some(_), Some(c)) if looks_like_larp_root(&c) => c,
            (Some(ed), _) => ed, (None, Some(c)) => c, (None, None) => PathBuf::from("."),
        };
        Self::from_root(root)
    }
    pub fn read_game_dir(&self) -> Option<PathBuf> {
        let text = decode_text(&fs::read(&self.game_dir_txt).ok()?);
        let unquoted = text.lines().map(str::trim).find(|l| !l.is_empty())?.trim_matches('"').trim_matches('\'').trim();
        (!unquoted.is_empty()).then(|| PathBuf::from(trim_trailing_sep(unquoted)))
    }
    pub fn write_game_dir(&self, dir: &Path) -> Result<()> {
        let raw = dir.to_string_lossy();
        let cleaned = trim_trailing_sep(raw.trim().trim_matches('"'));
        atomic_write(&self.game_dir_txt, "txt.new", format!("{cleaned}\r\n").as_bytes())
    }
    pub fn discover_settings_files(&self) -> Vec<TitleSettingsFile> {
        let mut found = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.data_dir) {
            for entry in entries.flatten().filter(|e| e.path().is_dir()) {
                let Some(title_id) = entry.file_name().to_str().map(str::to_owned) else { continue; };
                let (path, settings_path) = (entry.path(), entry.path().join("settings.ini"));
                let exists = settings_path.is_file();
                if exists || path.join("saves").is_dir() || path.join("storage").is_dir() || title_id.eq_ignore_ascii_case(DEFAULT_TITLE_ID) {
                    found.push(TitleSettingsFile { title_id, path: settings_path, exists });
                }
            }
        }
        found.sort_by(|a, b| b.title_id.eq_ignore_ascii_case(DEFAULT_TITLE_ID).cmp(&a.title_id.eq_ignore_ascii_case(DEFAULT_TITLE_ID)).then_with(|| a.title_id.cmp(&b.title_id)));
        if found.is_empty() { let path = self.default_settings_path(); found.push(TitleSettingsFile { title_id: DEFAULT_TITLE_ID.to_owned(), exists: path.is_file(), path }); }
        found
    }
    pub fn default_settings_path(&self) -> PathBuf { self.data_dir.join(DEFAULT_TITLE_ID).join("settings.ini") }
}

pub fn validate_game_dir(dir: Option<&Path>) -> GameDirStatus {
    let Some(path) = dir.filter(|p| !p.as_os_str().is_empty()) else { return GameDirStatus::Unset; };
    if !path.is_dir() { return GameDirStatus::NotFound; }
    if !path.join("game_scarlett_master.exe").is_file() { return GameDirStatus::MissingGameExe; }
    GameDirStatus::Valid { has_ttdb_graphics: path.join("data/ttdb/graphics/ttdb_graphics.ttpf").is_file() }
}

#[cfg(test)]
pub(crate) fn test_temp_dir(tag: &str) -> PathBuf {
    use std::{sync::atomic::{AtomicU64, Ordering}, time::{SystemTime, UNIX_EPOCH}};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = env::temp_dir().join(format!("larp-launcher-{tag}-{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&dir).unwrap(); dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_text_handles_utf16_le_be_and_utf8_boms() {
        let utf8_bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain("C:\\Games\\Larp\r\n".bytes()).collect();
        let utf16_le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("D:\\Игра\\Dump".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let utf16_be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("E:\\Dump".encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!((decode_text(&utf8_bom), decode_text(&utf16_le), decode_text(&utf16_be), decode_text(b"hello = world")), ("C:\\Games\\Larp\r\n".into(), "D:\\Игра\\Dump".into(), "E:\\Dump".into(), "hello = world".into()));
    }
    #[test]
    fn read_write_game_dir_and_validation() {
        let root = test_temp_dir("paths-gamedir");
        let (paths, game) = (LarpPaths::from_root(root.clone()), root.join("MyGame"));
        assert_eq!((paths.read_game_dir(), validate_game_dir(None)), (None, GameDirStatus::Unset));
        fs::create_dir_all(&game).unwrap(); paths.write_game_dir(&game).unwrap();
        assert_eq!((paths.read_game_dir().as_deref(), validate_game_dir(Some(&game))), (Some(game.as_path()), GameDirStatus::MissingGameExe));
        assert!(!fs::read(&paths.game_dir_txt).unwrap().starts_with(&[0xEF, 0xBB, 0xBF]));
        fs::write(game.join("game_scarlett_master.exe"), b"").unwrap();
        assert_eq!(validate_game_dir(Some(&game)), GameDirStatus::Valid { has_ttdb_graphics: false });
        let ttdb = game.join("data/ttdb/graphics");
        fs::create_dir_all(&ttdb).unwrap(); fs::write(ttdb.join("ttdb_graphics.ttpf"), b"ok").unwrap();
        assert_eq!((validate_game_dir(Some(&game)), validate_game_dir(Some(&root.join("DoesNotExist")))), (GameDirStatus::Valid { has_ttdb_graphics: true }, GameDirStatus::NotFound));
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn discover_settings_files_fallback_and_multi_title() {
        let root = test_temp_dir("paths-discover");
        let paths = LarpPaths::from_root(root.clone());
        let init = paths.discover_settings_files();
        assert_eq!((init.len(), init[0].title_id.as_str(), init[0].exists), (1, DEFAULT_TITLE_ID, false));
        for id in ["7952987A", "11223344"] { let d = paths.data_dir.join(id); fs::create_dir_all(&d).unwrap(); fs::write(d.join("settings.ini"), "[picture]\n").unwrap(); }
        let d = paths.discover_settings_files();
        assert_eq!((d.len(), d[0].title_id.as_str(), d[0].exists, d[1].title_id.as_str(), d[1].exists), (2, "7952987A", true, "11223344", true));
        let _ = fs::remove_dir_all(&root);
    }
}
