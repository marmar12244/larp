//! Comment-preserving parser and atomic writer for `Larp\options.ini`.

use std::{fs, path::Path};
use anyhow::Result;
use crate::paths::{atomic_write, decode_text, format_ini_line, parse_ini_entry};

const DEFAULT_OPTIONS_INI: &str = "\
; LarpCity launcher options (read by bin\\launch.ps1 and LarpLauncher.exe)\n;\n\
; frame_rate: 30, 40, or 60 (leave commented out for the title's default)\n# frame_rate = 60\n;\n\
; stream_budget: streamed texture & geometry memory cap in MiB, or default\n\
; Recommended: default (16 GB+ VRAM), 3000 (12 GB), 2500 (8-10 GB), 1500 (6 GB)\nstream_budget = default\n";

#[derive(Clone, Debug)]
pub struct OptionsIni { pub frame_rate: Option<u32>, pub stream_budget: Option<u32>, pub source_exists: bool, lines: Vec<String> }

fn is_commented_key_line(line: &str, key: &str) -> bool {
    let t = line.trim();
    t.starts_with([';', '#']) && t.trim_start_matches([';', '#', ' ', '\t']).split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
}
fn parse_pos_u32(val: &str, target: &mut Option<u32>) {
    if val.is_empty() || val.eq_ignore_ascii_case("default") { *target = None; }
    else if let Ok(v) = val.parse::<u32>() && v > 0 { *target = Some(v); }
}
fn upsert_key(lines: &mut Vec<String>, key: &str, value: &str) {
    let active: Vec<usize> = lines.iter().enumerate().filter_map(|(i, l)| parse_ini_entry(l).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)).then_some(i)).collect();
    if let Some(&last) = active.last() {
        for &dup in &active[..active.len() - 1] { lines[dup] = format!("# {}", lines[dup].trim_start()); }
        lines[last] = format_ini_line(&lines[last], key, value);
    } else if let Some(idx) = lines.iter().rposition(|l| is_commented_key_line(l, key)) {
        lines[idx] = format_ini_line(lines[idx].trim().trim_start_matches([';', '#', ' ', '\t']), key, value);
    } else { lines.push(format!("{key} = {value}")); }
}

impl OptionsIni {
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read(path) { Ok(b) => Self { source_exists: true, ..Self::parse(&decode_text(&b)) }, Err(_) => Self { source_exists: false, ..Self::parse(DEFAULT_OPTIONS_INI) } }
    }
    pub fn parse(text: &str) -> Self {
        let lines: Vec<String> = text.trim_start_matches('\u{FEFF}').lines().map(str::to_owned).collect();
        let (mut frame_rate, mut stream_budget) = (None, None);
        for (k, v) in lines.iter().filter_map(|l| parse_ini_entry(l)) {
            if k.eq_ignore_ascii_case("frame_rate") { parse_pos_u32(v, &mut frame_rate); }
            else if k.eq_ignore_ascii_case("stream_budget") { parse_pos_u32(v, &mut stream_budget); }
        }
        Self { frame_rate, stream_budget, source_exists: true, lines }
    }
    pub fn apply_changes(&mut self, frame_rate: Option<u32>, stream_budget: Option<u32>) {
        self.frame_rate = frame_rate; self.stream_budget = stream_budget;
        match frame_rate {
            Some(fps) => upsert_key(&mut self.lines, "frame_rate", &fps.to_string()),
            None => for line in &mut self.lines { if parse_ini_entry(line).is_some_and(|(k, _)| k.eq_ignore_ascii_case("frame_rate")) { *line = format!("# {}", line.trim_start()); } },
        }
        upsert_key(&mut self.lines, "stream_budget", &stream_budget.map_or_else(|| "default".to_owned(), |mb| mb.to_string()));
    }
    pub fn reset_to_safe_defaults(&mut self) { self.apply_changes(None, None); }
    pub fn render(&self) -> String { format!("{}\n", self.lines.join("\n")) }
    pub fn save(&self, path: &Path) -> Result<()> { atomic_write(path, "ini.new", self.render().as_bytes()) }
}

#[derive(Clone, Debug, Default)]
pub struct MenuStyleIni { entries: Vec<(String, String)>, pub source_exists: bool }
impl MenuStyleIni {
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(b) = fs::read(path) else { return Self::default(); };
        let entries = decode_text(&b).lines().filter_map(|l| parse_ini_entry(l).map(|(k, v)| (k.to_owned(), v.to_owned()))).collect();
        Self { entries, source_exists: true }
    }
    pub fn get(&self, key: &str) -> Option<&str> { self.entries.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str()) }
    pub fn set(&mut self, key: &str, value: &str) {
        if let Some((_, v)) = self.entries.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) { *v = value.to_owned(); }
        else { self.entries.push((key.to_owned(), value.to_owned())); }
    }
    pub fn save(&self, path: &Path) -> Result<()> { atomic_write(path, "ini.new", self.entries.iter().map(|(k, v)| format!("{k} = {v}\n")).collect::<String>().as_bytes()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_temp_dir;

    #[test]
    fn parses_preserves_comments_and_comments_out_frame_rate_none() {
        let mut doc = OptionsIni::parse("\u{FEFF}; Header comment\nframe_rate = 60 ; cap for smoothness\n; Budget note\nstream_budget = 2500 # 8GB VRAM\n");
        assert_eq!((doc.frame_rate, doc.stream_budget), (Some(60), Some(2500)));
        doc.apply_changes(Some(40), Some(3000));
        assert_eq!(doc.render(), "; Header comment\nframe_rate = 40 ; cap for smoothness\n; Budget note\nstream_budget = 3000 # 8GB VRAM\n");
        doc.reset_to_safe_defaults();
        assert_eq!((doc.frame_rate, doc.stream_budget), (None, None));
        assert_eq!(doc.render(), "; Header comment\n# frame_rate = 40 ; cap for smoothness\n; Budget note\nstream_budget = default # 8GB VRAM\n");
        doc.apply_changes(Some(30), None);
        assert_eq!(doc.render(), "; Header comment\nframe_rate = 30 ; cap for smoothness\n; Budget note\nstream_budget = default # 8GB VRAM\n");
    }
    #[test]
    fn load_default_and_atomic_save_roundtrip() {
        let dir = test_temp_dir("opts");
        let path = dir.join("options.ini");
        let mut doc = OptionsIni::load_or_default(&path);
        assert_eq!((doc.source_exists, doc.frame_rate, doc.stream_budget), (false, None, None));
        doc.apply_changes(Some(60), Some(2000)); doc.save(&path).unwrap();
        assert!(path.is_file() && !path.with_extension("ini.new").exists());
        let r = OptionsIni::load_or_default(&path);
        assert_eq!((r.source_exists, r.frame_rate, r.stream_budget), (true, Some(60), Some(2000)));
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn menu_style_ini_preserves_other_keys_on_update_and_append() {
        let dir = test_temp_dir("menu-style");
        let path = dir.join("data/7952987A/menu_style.ini");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "advisor = 1\nfg_backend = dlss\ncontrols = auto\nstyle = dark\n").unwrap();
        let mut doc = MenuStyleIni::load_or_default(&path);
        assert!(doc.source_exists);
        assert_eq!((doc.get("advisor"), doc.get("controls"), doc.get("prompts")), (Some("1"), Some("auto"), None));
        doc.set("controls", "pad"); doc.set("prompts", "playstation"); doc.save(&path).unwrap();
        let r = MenuStyleIni::load_or_default(&path);
        assert_eq!((r.get("advisor"), r.get("fg_backend"), r.get("controls"), r.get("style"), r.get("prompts")), (Some("1"), Some("dlss"), Some("pad"), Some("dark"), Some("playstation")));
        let _ = fs::remove_dir_all(&dir);
    }
}
