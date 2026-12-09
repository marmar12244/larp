//! Dynamic parser and comment-preserving editor for per-title `data/<title_id>/settings.ini`.

use std::{fs, path::{Path, PathBuf}};
use anyhow::Result;
use larp_game::settings::{Page, SETTINGS, Setting, When};
use crate::paths::{atomic_write, decode_text, format_ini_line, parse_ini_entry};

#[derive(Clone, Debug, PartialEq, Eq)] pub enum SettingSection { Picture, Untested, Layer, Other(String) }
#[derive(Clone, Debug, PartialEq, Eq)] pub enum ValueKind { Toggle, Choices(Vec<String>), Path, FreeText }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingCategory {
    DisplayOutput, UpscalingSharpening, FrameGenLatency, CameraHardware,
    UntestedShadowsRt, UntestedTexturesLod, UntestedWaterVolumetrics, UntestedWorldQuality, LayerStartup, Other,
}
impl SettingCategory {
    pub fn title(self) -> &'static str {
        match self {
            Self::DisplayOutput => "Display & Output", Self::UpscalingSharpening => "Upscaling & Sharpening",
            Self::FrameGenLatency => "Frame Gen & Latency", Self::CameraHardware => "Camera & Hardware",
            Self::UntestedShadowsRt => "Shadows & Ray Tracing", Self::UntestedTexturesLod => "Textures & LOD",
            Self::UntestedWaterVolumetrics => "Water & Volumetrics", Self::UntestedWorldQuality => "World & General Quality",
            Self::LayerStartup => "Layer & Startup", Self::Other => "Other",
        }
    }
    pub fn is_untested(self) -> bool { matches!(self, Self::UntestedShadowsRt | Self::UntestedTexturesLod | Self::UntestedWaterVolumetrics | Self::UntestedWorldQuality) }
}

#[derive(Clone, Debug)]
pub struct ParsedSetting {
    pub key: String, pub section: SettingSection, pub category: SettingCategory, pub label: String,
    pub description: String, pub when_note: Option<String>, pub env_override: Option<String>,
    pub value_kind: ValueKind, pub current_value: String, pub line_index: usize,
}
impl ParsedSetting {
    pub fn is_modified(&self) -> bool { let t = self.current_value.trim(); !t.is_empty() && !t.eq_ignore_ascii_case("default") }
    pub fn matches_query(&self, query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() { return true; }
        let fields = [self.key.to_ascii_lowercase(), self.label.to_ascii_lowercase(), self.description.to_ascii_lowercase(), self.current_value.to_ascii_lowercase(), self.category.title().to_ascii_lowercase(), self.env_override.as_deref().unwrap_or("").to_ascii_lowercase()];
        trimmed.split_whitespace().all(|term| { let t = term.to_ascii_lowercase(); fields.iter().any(|f| f.contains(&t)) || matches!(&self.value_kind, ValueKind::Choices(cs) if cs.iter().any(|c| c.to_ascii_lowercase().contains(&t))) })
    }
}

#[derive(Clone, Debug)] pub struct SettingsIniDoc { pub settings: Vec<ParsedSetting>, pub source_exists: bool, lines: Vec<String> }

fn setting_values_text(s: &Setting) -> String {
    let nums: Vec<Option<i64>> = s.choices.iter().map(|c| c.text.parse::<i64>().ok().filter(|&n| n as f64 == c.value)).collect();
    if nums.len() > 4 && nums.iter().all(Option::is_some) && nums.windows(2).all(|w| w[1].unwrap() == w[0].unwrap() + 1) {
        return format!("default, {} to {}", s.choices[0].text, s.choices[s.choices.len() - 1].text);
    }
    std::iter::once("default").chain(s.choices.iter().map(|c| c.text)).collect::<Vec<_>>().join(", ")
}
fn when_text(when: When) -> String {
    match when { When::Now => "Takes effect at once.".into(), When::Reset => "Takes effect at once: the title makes its renderer's resources again.".into(), When::Start(why) => format!("Takes effect at the next start ({why}).") }
}
fn classify_section(name: &str) -> SettingSection {
    match name.trim().to_ascii_lowercase().as_str() { "picture" => SettingSection::Picture, "untested" => SettingSection::Untested, "layer" => SettingSection::Layer, other => SettingSection::Other(other.to_owned()) }
}
fn categorize(section: &SettingSection, key: &str) -> SettingCategory {
    let k = key.to_ascii_lowercase();
    match section {
        SettingSection::Layer => SettingCategory::LayerStartup,
        SettingSection::Other(_) => SettingCategory::Other,
        SettingSection::Picture => match k.as_str() {
            "upscaler" | "upscaler_mode" | "upscaler_sharpening" | "scaling_mode" | "taa" => SettingCategory::UpscalingSharpening,
            "frame_generation" | "frame_generator" | "reflex" | "antilag2" => SettingCategory::FrameGenLatency,
            "first_person" | "texture_detail" | "nvapi_cvv" | "darner_mouse" => SettingCategory::CameraHardware,
            "language" | "resolution" | "frame_rate" | "sync_interval" | "gamma" | "exposure" | "borderless" | "hud_placement" | "hud_scale" | "motion_blur" | "motion_blur_limit" | "motion_blur_scale" => SettingCategory::DisplayOutput,
            _ if ["upscal", "sharpen", "taa"].iter().any(|p| k.contains(p)) => SettingCategory::UpscalingSharpening,
            _ if ["frame_gen", "reflex", "latency"].iter().any(|p| k.contains(p)) => SettingCategory::FrameGenLatency,
            _ if ["camera", "nvapi", "texture"].iter().any(|p| k.contains(p)) => SettingCategory::CameraHardware,
            _ => SettingCategory::DisplayOutput,
        },
        SettingSection::Untested => {
            if ["water_", "volumetrics_", "deepsurface_"].iter().any(|p| k.starts_with(p)) { SettingCategory::UntestedWaterVolumetrics }
            else if k.starts_with("rt_") || k == "lighting_quality" || ["shadow", "bvh", "global_illumination", "mirror", "reflection", "ssro", "alpha_transmission", "lens_flares"].iter().any(|p| k.contains(p)) { SettingCategory::UntestedShadowsRt }
            else if matches!(k.as_str(), "vehicle_hd_count" | "tessellation") || ["texture", "lod", "distance", "small_cull", "imposter", "pom_", "decal", "mip"].iter().any(|p| k.contains(p)) { SettingCategory::UntestedTexturesLod }
            else { SettingCategory::UntestedWorldQuality }
        }
    }
}
fn humanize_key(key: &str) -> String {
    let mut out = String::new();
    for (idx, part) in key.split('_').filter(|p| !p.is_empty()).enumerate() {
        if idx > 0 { out.push(' '); }
        let mut chars = part.chars();
        if let Some(first) = chars.next() { if idx == 0 { out.extend(first.to_uppercase()); } else { out.push(first); } out.push_str(chars.as_str()); }
    }
    if out.is_empty() { key.to_owned() } else { out }
}
fn split_label_and_description(joined: &str) -> (String, String) {
    let t = joined.trim();
    if t.is_empty() { return (String::new(), String::new()); }
    match (t.find(".. "), t.find(". ")) {
        (Some(dd), Some(sd)) if dd <= sd => (t[..=dd].trim().to_owned(), t[dd + 3..].trim().to_owned()),
        (Some(dd), None) => (t[..=dd].trim().to_owned(), t[dd + 3..].trim().to_owned()),
        (_, Some(sd)) => (t[..sd].trim().to_owned(), t[sd + 2..].trim().to_owned()),
        (None, None) => (t.trim_end_matches('.').trim().to_owned(), String::new()),
    }
}
fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    (!n.is_empty() && n.len() <= h.len()).then(|| h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))).flatten()
}
fn extract_env_override(meta: &str) -> (String, Option<String>) {
    let (bytes, mut from) = (meta.as_bytes(), 0);
    while let Some(rel) = meta[from..].find("LARP_") {
        let (start, mut end) = (from + rel, from + rel + 5);
        while end < bytes.len() && (bytes[end].is_ascii_uppercase() || bytes[end].is_ascii_digit() || bytes[end] == b'_') { end += 1; }
        if meta[end..].trim_start().to_ascii_lowercase().starts_with("wins") { return (meta[..start].trim_end().to_owned(), Some(meta[start..end].to_owned())); }
        from = end;
    }
    (meta.to_owned(), None)
}
fn parse_values_kind(values_str: &str) -> ValueKind {
    let clean = values_str.trim().trim_end_matches('.').trim();
    if clean.is_empty() { return ValueKind::FreeText; }
    let lower = clean.to_ascii_lowercase();
    if ["folder's path", "folder path", "a path"].iter().any(|p| lower.contains(p)) { return ValueKind::Path; }
    let mut choices: Vec<String> = Vec::new();
    let mut push_unique = |s: String| { if !choices.iter().any(|c| c.eq_ignore_ascii_case(&s)) { choices.push(s); } };
    for raw_tok in clean.split(',') {
        let t = raw_tok.trim().trim_end_matches('.').trim();
        let tok = if t.to_ascii_lowercase().starts_with("default (") && t.ends_with(')') { "default".to_owned() } else { t.to_owned() };
        if tok.is_empty() { continue; }
        if let Some((a, b)) = tok.split_once(" to ") && let (Ok(start), Ok(end)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) && start <= end && (end - start) <= 256 {
            for n in start..=end { push_unique(n.to_string()); }
            continue;
        }
        push_unique(tok);
    }
    if choices.is_empty() { return ValueKind::FreeText; }
    if let Some(pos) = choices.iter().position(|c| c.eq_ignore_ascii_case("default")) { if pos != 0 { let def = choices.remove(pos); choices.insert(0, def); } }
    else { choices.insert(0, "default".to_owned()); }
    if choices.len() == 3 && choices[0].eq_ignore_ascii_case("default") && ((choices[1].eq_ignore_ascii_case("off") && choices[2].eq_ignore_ascii_case("on")) || (choices[1].eq_ignore_ascii_case("on") && choices[2].eq_ignore_ascii_case("off"))) { return ValueKind::Toggle; }
    if choices.len() >= 2 { ValueKind::Choices(choices) } else { ValueKind::FreeText }
}

type CommentMeta = (String, String, Option<String>, Option<String>, Option<ValueKind>);
type FallbackMeta = (String, String, Option<String>, Option<String>, ValueKind);

fn parse_comment_block(comment_lines: &[String]) -> CommentMeta {
    let (mut desc_lines, mut meta_lines, mut in_meta) = (Vec::new(), Vec::new(), false);
    for t in comment_lines.iter().map(|l| l.trim()).filter(|t| !t.is_empty()) {
        if !in_meta && find_ascii_ci(t, "Values:").is_some() { in_meta = true; }
        if in_meta { meta_lines.push(t); } else { desc_lines.push(t); }
    }
    let (label, description) = split_label_and_description(&desc_lines.join(" "));
    if meta_lines.is_empty() { return (label, description, None, None, None); }
    let meta_joined = meta_lines.join(" ");
    let after_values = find_ascii_ci(&meta_joined, "Values:").map_or(meta_joined.as_str(), |i| meta_joined[i + 7..].trim());
    let (without_env, env_override) = extract_env_override(after_values);
    let (values_part, when_note) = match find_ascii_ci(&without_env, "Takes effect") {
        Some(idx) => { let w = without_env[idx..].trim(); (without_env[..idx].trim().trim_end_matches('.').trim(), (!w.is_empty()).then(|| w.to_owned())) }
        None => (without_env.trim().trim_end_matches('.').trim(), None),
    };
    (label, description, when_note, env_override, (!values_part.is_empty()).then(|| parse_values_kind(values_part)))
}
fn fallback_from_registry(key: &str) -> Option<FallbackMeta> {
    if let Some(s) = SETTINGS.iter().find(|s| s.key == key) { return Some((s.label.into(), s.about.into(), Some(when_text(s.when)), s.env.map(str::to_owned), parse_values_kind(&setting_values_text(s)))); }
    match key.to_ascii_lowercase().as_str() {
        "pipeline_cache_dir" => Some(("Pipeline cache folder".into(), "Where compiled pipelines and pipeline lists are kept instead of cache/pipelines.".into(), Some("Takes effect at the next start.".into()), Some("LARP_PIPELINE_CACHE_DIR".into()), ValueKind::Path)),
        "keep_graphics_pipelines" => Some(("Keep warmed graphics pipelines resident in system RAM".into(), "Enable only on PCs with 64 GB or more of installed system RAM and sufficient commit headroom.".into(), Some("Takes effect at the next start.".into()), Some("LARP_KEEP_GRAPHICS_PIPELINES".into()), ValueKind::Toggle)),
        "darner_mouse" => Some(("Darner mouse".into(), "Use Darner raw mouse input handling.".into(), Some("Takes effect at once.".into()), None, ValueKind::Toggle)),
        "antilag2" => Some(("AMD Anti-Lag 2".into(), "Enable AMD Radeon Anti-Lag 2 latency reduction on supported GPUs.".into(), Some("Takes effect at the next start.".into()), None, ValueKind::Toggle)),
        "borderless" => Some(("Borderless fullscreen".into(), "Run the game window in borderless fullscreen mode.".into(), Some("Takes effect at the next start.".into()), None, ValueKind::Toggle)),
        _ => None,
    }
}

impl SettingsIniDoc {
    pub fn default_ini_text() -> String {
        let mut out = String::from(
            "; The compatibility layer's settings for this title: the title's graphics settings, which the\n\
; console build has no menu for, and the layer's own options.\n;\n\
; `default` leaves the title's own value (the layer's, for one of the layer's options): with every key at\n\
; default this file changes nothing. The menu over the game (F10) shows the same options and writes\n\
; each change here at once, keeping these comments. An environment variable that sets the same thing\n\
; (each option's comment names it) wins over this file. Unknown keys and values not listed are\n\
; reported in the log and ignored.\n");
        for (page, header, sec) in [
            (Page::Picture, "; Settings whose effect was read in the title's code.\n", "picture"),
            (Page::Untested, "; Untested: settings the title reads whose effect on this host is not known. Quality levels:\n; low, medium, high, ultra.\n", "untested"),
        ] {
            out.push_str(&format!("\n{header}[{sec}]\n"));
            for s in SETTINGS.iter().filter(|s| s.page == page) {
                out.push_str(&format!("\n; {}. {}\n; Values: {}. {}", s.label, s.about, setting_values_text(s), when_text(s.when)));
                if let Some(var) = s.env { out.push_str(&format!(" {var} wins over it.")); }
                out.push_str(&format!("\n{} = default\n", s.key));
            }
        }
        out.push_str("\n; Layer settings read at startup.\n[layer]\n\n\
; Pipeline cache folder. Where compiled pipelines (the driver's blobs) and the lists of the title's\n\
; pipelines are kept, in place of the `pipelines` folder of the cache. A path with `;` or `#` in it\n\
; cannot be written here (the variable takes any).\n\
; Values: default, a folder's path. Takes effect at the next start. LARP_PIPELINE_CACHE_DIR wins over it.\n\
pipeline_cache_dir = default\n\n\
; Keep warmed graphics pipelines resident in system RAM. Enable only on PCs with 64 GB\n\
; or more of installed system RAM and sufficient commit headroom.\n\
; Values: default (off), off, on. Takes effect at the next start. LARP_KEEP_GRAPHICS_PIPELINES wins.\n\
keep_graphics_pipelines = default\n");
        out
    }
    pub fn load_or_default(path: &Path) -> Self {
        match fs::read(path) { Ok(b) => Self::parse(&decode_text(&b), true), Err(_) => Self::parse(&Self::default_ini_text(), false) }
    }
    pub fn parse(text: &str, source_exists: bool) -> Self {
        let lines: Vec<String> = text.trim_start_matches('\u{FEFF}').lines().map(|line| {
            if let Some((old, _)) = parse_ini_entry(line) && let Some(new) = larp_game::settings::renamed_key(old) { return line.replacen(old, new, 1); }
            line.to_owned()
        }).collect();
        let (mut settings, mut current_section, mut pending) = (Vec::<ParsedSetting>::new(), SettingSection::Other(String::new()), Vec::new());
        for (line_index, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() { pending.clear(); }
            else if trimmed.starts_with('[') && trimmed.ends_with(']') { current_section = classify_section(&trimmed[1..trimmed.len() - 1]); pending.clear(); }
            else if trimmed.starts_with([';', '#']) { pending.push(trimmed.trim_start_matches([';', '#']).trim().to_owned()); }
            else if let Some((key, value)) = parse_ini_entry(line) {
                let (cm_label, cm_desc, cm_when, cm_env, cm_kind) = parse_comment_block(&pending);
                pending.clear();
                let fb = fallback_from_registry(key);
                let parsed = ParsedSetting {
                    key: key.to_owned(), section: current_section.clone(), category: categorize(&current_section, key),
                    label: if !cm_label.is_empty() { cm_label } else { fb.as_ref().map_or_else(|| humanize_key(key), |f| f.0.clone()) },
                    description: if !cm_desc.is_empty() { cm_desc } else { fb.as_ref().map_or_else(String::new, |f| f.1.clone()) },
                    when_note: cm_when.or_else(|| fb.as_ref().and_then(|f| f.2.clone())),
                    env_override: cm_env.or_else(|| fb.as_ref().and_then(|f| f.3.clone())),
                    value_kind: cm_kind.or_else(|| fb.map(|f| f.4)).unwrap_or(ValueKind::FreeText),
                    current_value: value.to_owned(), line_index,
                };
                if let Some(ex) = settings.iter_mut().find(|s| s.key.eq_ignore_ascii_case(key)) { *ex = parsed; } else { settings.push(parsed); }
            }
        }
        Self { settings, source_exists, lines }
    }
    pub fn set_value(&mut self, key: &str, value: &str) -> bool {
        let (canonical, val) = (larp_game::settings::renamed_key(key).unwrap_or(key), match value.trim() { "" => "default", v => v });
        if let Some(s) = self.settings.iter_mut().find(|s| s.key.eq_ignore_ascii_case(canonical)) {
            s.current_value = val.to_owned();
            if let Some(slot) = self.lines.get_mut(s.line_index) { *slot = format_ini_line(slot, &s.key, val); }
            return true;
        }
        let section = if canonical.eq_ignore_ascii_case("pipeline_cache_dir") || canonical.eq_ignore_ascii_case("keep_graphics_pipelines") { Some(("layer", SettingSection::Layer)) }
            else { SETTINGS.iter().find(|s| s.key == canonical).map(|s| match s.page { Page::Picture => ("picture", SettingSection::Picture), Page::Untested => ("untested", SettingSection::Untested) }) };
        let Some((sec_str, sec_enum)) = section else { return false; };
        let (header, new_line) = (format!("[{sec_str}]"), format!("{canonical} = {val}"));
        let insert_idx = if let Some(start) = self.lines.iter().position(|l| l.trim().eq_ignore_ascii_case(&header)) {
            let end = self.lines[start + 1..].iter().position(|l| l.trim().starts_with('[')).map_or(self.lines.len(), |n| start + 1 + n);
            let pos = (start + 1..end).rev().find(|&i| parse_ini_entry(&self.lines[i]).is_some()).unwrap_or(start) + 1;
            self.lines.insert(pos, new_line);
            for s in &mut self.settings { if s.line_index >= pos { s.line_index += 1; } }
            pos
        } else {
            if !self.lines.is_empty() && !self.lines.last().is_some_and(|l| l.trim().is_empty()) { self.lines.push(String::new()); }
            self.lines.push(header); let pos = self.lines.len(); self.lines.push(new_line); pos
        };
        let (label, description, when_note, env_override, value_kind) = fallback_from_registry(canonical).unwrap_or_else(|| (humanize_key(canonical), String::new(), None, None, ValueKind::FreeText));
        self.settings.push(ParsedSetting { key: canonical.to_owned(), category: categorize(&sec_enum, canonical), section: sec_enum, label, description, when_note, env_override, value_kind, current_value: val.to_owned(), line_index: insert_idx });
        true
    }
    pub fn reset_to_safe_defaults(&mut self) { for key in self.settings.iter().map(|s| s.key.clone()).collect::<Vec<_>>() { self.set_value(&key, "default"); } }
    pub fn modified_count(&self) -> usize { self.settings.iter().filter(|s| s.is_modified()).count() }
    pub fn pipeline_cache_dir(&self) -> Option<PathBuf> {
        let s = self.settings.iter().find(|s| s.key.eq_ignore_ascii_case("pipeline_cache_dir"))?;
        let cleaned = s.is_modified().then(|| s.current_value.trim().trim_matches('"').trim_matches('\''))?;
        (!cleaned.is_empty()).then(|| PathBuf::from(cleaned))
    }
    pub fn render(&self) -> String { format!("{}\n", self.lines.join("\n")) }
    pub fn save(&self, path: &Path) -> Result<()> { atomic_write(path, "ini.new", self.render().as_bytes()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_temp_dir;

    #[test] fn parses_every_default_f10_setting_and_layer_keys_dynamically() {
        let doc = SettingsIniDoc::parse(&SettingsIniDoc::default_ini_text(), false);
        assert_eq!((doc.settings.len(), doc.modified_count(), doc.pipeline_cache_dir()), (SETTINGS.len() + 2, 0, None));
        for def in SETTINGS {
            let p = doc.settings.iter().find(|s| s.key == def.key).unwrap_or_else(|| panic!("missing setting {}", def.key));
            assert_eq!((p.label.as_str(), p.description.as_str(), p.env_override.as_deref(), p.when_note.is_some(), p.is_modified()), (def.label, def.about, def.env, true, false), "mismatch for {}", def.key);
        }
        match &doc.settings.iter().find(|s| s.key == "gamma").unwrap().value_kind {
            ValueKind::Choices(c) => assert_eq!((c.len(), c[0].as_str(), c[1].as_str(), c[31].as_str()), (32, "default", "0", "30")),
            other => panic!("expected Choices for gamma, got {other:?}"),
        }
        assert_eq!(doc.settings.iter().find(|s| s.key == "motion_blur").unwrap().value_kind, ValueKind::Toggle);
        let keep = doc.settings.iter().find(|s| s.key == "keep_graphics_pipelines").unwrap();
        assert_eq!((&keep.section, keep.category, &keep.value_kind, keep.env_override.as_deref()), (&SettingSection::Layer, SettingCategory::LayerStartup, &ValueKind::Toggle, Some("LARP_KEEP_GRAPHICS_PIPELINES")));
        let cache = doc.settings.iter().find(|s| s.key == "pipeline_cache_dir").unwrap();
        assert_eq!((&cache.value_kind, cache.env_override.as_deref()), (&ValueKind::Path, Some("LARP_PIPELINE_CACHE_DIR")));
    }
    #[test] fn preserves_all_comments_and_inline_comments_on_edit_and_reset() {
        let mut doc = SettingsIniDoc::parse("\u{FEFF}; Top comment\n[picture]\n\n; Upscaler. Pick an upscaler.\n; Values: default, off, dlss, fsr, dittosr. Takes effect at once. LARP_UPSCALER wins over it.\nupscaler = fsr ; my custom note\n\n; Motion blur. Blur toggle.\n; Values: default, off, on. Takes effect at once.\nmotion_blur = off # crisp image\n\n[layer]\n; Pipeline cache folder. Custom path.\n; Values: default, a folder's path. Takes effect at the next start. LARP_PIPELINE_CACHE_DIR wins over it.\npipeline_cache_dir = D:\\LarpCache ; fast nvme\n", true);
        assert_eq!((doc.modified_count(), doc.pipeline_cache_dir()), (3, Some(PathBuf::from("D:\\LarpCache"))));
        assert!(doc.set_value("upscaler", "dlss") && doc.set_value("motion_blur", "on"));
        let r = doc.render();
        for exp in ["; Top comment\n", "upscaler = dlss ; my custom note\n", "motion_blur = on # crisp image\n", "pipeline_cache_dir = D:\\LarpCache ; fast nvme\n"] { assert!(r.contains(exp)); }
        doc.reset_to_safe_defaults();
        assert_eq!((doc.modified_count(), doc.pipeline_cache_dir()), (0, None));
        let reset = doc.render();
        for exp in ["upscaler = default ; my custom note\n", "motion_blur = default # crisp image\n", "pipeline_cache_dir = default ; fast nvme\n"] { assert!(reset.contains(exp)); }
    }
    #[test] fn search_query_and_atomic_save_work() {
        let mut doc = SettingsIniDoc::parse(&SettingsIniDoc::default_ini_text(), false);
        let dlss: Vec<&str> = doc.settings.iter().filter(|s| s.matches_query("dlss")).map(|s| s.key.as_str()).collect();
        assert!(dlss.contains(&"upscaler") && dlss.contains(&"frame_generator") && doc.set_value("resolution", "2560x1440") && doc.modified_count() == 1);
        let dir = test_temp_dir("settings");
        let path = dir.join("data/7952987A/settings.ini");
        doc.save(&path).unwrap();
        let reloaded = SettingsIniDoc::load_or_default(&path);
        assert!(reloaded.source_exists && reloaded.settings.iter().find(|s| s.key == "resolution").unwrap().current_value == "2560x1440");
        let _ = fs::remove_dir_all(&dir);
    }
    #[test] fn commentless_picture_toggle_keys_parse_as_toggles() {
        let doc = SettingsIniDoc::parse("[picture]\ndarner_mouse = default\nantilag2 = default\nborderless = default\n", true);
        for (key, cat) in [("darner_mouse", SettingCategory::CameraHardware), ("antilag2", SettingCategory::FrameGenLatency), ("borderless", SettingCategory::DisplayOutput)] {
            let s = doc.settings.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("missing {key}"));
            assert_eq!((&s.value_kind, s.category), (&ValueKind::Toggle, cat));
        }
    }
}
