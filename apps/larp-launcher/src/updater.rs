//! Self-contained GitHub Releases updater and folder-merging ZIP extractor for `LarpLauncher`.

use std::{
    collections::{HashMap, HashSet}, ffi::OsStr, fs::{self, File}, io::{Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf}, process::{Command, Stdio}, sync::atomic::{AtomicU64, Ordering}, time::{SystemTime, UNIX_EPOCH},
};
use anyhow::{Context, Result, anyhow, bail};
use crate::paths::{LarpPaths, decode_text};
#[cfg(windows)] use {crate::launcher::CREATE_NO_WINDOW, std::os::windows::process::CommandExt};

pub const GITHUB_OWNER: &str = "larpcity";
pub const GITHUB_REPO: &str = "larp";
pub const RELEASES_API_URL: &str = "https://api.github.com/repos/larpcity/larp/releases";
pub const RELEASE_MARKER_FILE: &str = "larp_release.txt";
pub const MAX_ZIP_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_ZIP_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_API_JSON_BYTES: u64 = 8 * 1024 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = "LarpLauncher/0.1.0 (+https://github.com/larpcity/larp)";
const CURL_BIN: &str = if cfg!(windows) { "curl.exe" } else { "curl" };
const ALLOWED_HOSTS: &[&str] = &["github.com", "api.github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com", "codeload.github.com"];

fn hidden_cmd(program: impl AsRef<OsStr>) -> Command { let mut c = Command::new(program); #[cfg(windows)] c.creation_flags(CREATE_NO_WINDOW); c }
fn ensure_dir(path: &Path, label: &str) -> Result<()> { fs::create_dir_all(path).with_context(|| format!("failed to create {label} {}", path.display())) }
fn ensure_parent(path: &Path, label: &str) -> Result<()> { path.parent().map_or(Ok(()), |p| ensure_dir(p, label)) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum PlatformTarget { WindowsNvidia, WindowsAmd, LinuxProton, Unknown }
impl PlatformTarget {
    pub fn asset_hint(self) -> Option<&'static str> { match self { Self::WindowsNvidia => Some("windows-nvidia-update.zip"), Self::WindowsAmd => Some("windows-amd-update.zip"), Self::LinuxProton => Some("linux-proton-update.zip"), Self::Unknown => None } }
    pub fn label(self) -> &'static str { match self { Self::WindowsNvidia => "Windows (NVIDIA)", Self::WindowsAmd => "Windows (AMD)", Self::LinuxProton => "Linux / Proton", Self::Unknown => "Unknown (select manually)" } }
}
#[derive(Clone, Debug, PartialEq, Eq)] pub struct ReleaseAsset { pub name: String, pub download_url: String, pub size: u64 }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct ReleaseInfo { pub tag_name: String, pub name: String, pub published_at: String, pub prerelease: bool, pub body: String, pub html_url: String, pub assets: Vec<ReleaseAsset> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum UpdateStage { Idle, FetchingReleases, Downloading, Extracting, Complete, Failed }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct UpdateProgress { pub stage: UpdateStage, pub downloaded_bytes: u64, pub total_bytes: Option<u64>, pub files_extracted: usize, pub total_files: usize, pub current_file: String }
impl UpdateProgress { fn extracting(stage: UpdateStage, files_extracted: usize, total_files: usize, current_file: String) -> Self { Self { stage, downloaded_bytes: 0, total_bytes: None, files_extracted, total_files, current_file } } }
#[derive(Clone, Debug, PartialEq, Eq)] pub struct InstallSummary { pub files_written: usize, pub files_skipped_protected: usize, pub self_updated: bool }

pub fn save_installed_release_tag(root: &Path, tag: &str) -> Result<()> {
    let trimmed = tag.trim();
    if trimmed.is_empty() { return Ok(()); }
    ensure_dir(root, "root directory")?;
    let marker = root.join(RELEASE_MARKER_FILE);
    fs::write(&marker, format!("{trimmed}\n")).with_context(|| format!("failed to write {}", marker.display()))
}
pub fn detect_installed_version(paths: &LarpPaths) -> Option<String> {
    if let Ok(b) = fs::read(paths.root.join(RELEASE_MARKER_FILE)) && let Some(first) = decode_text(&b).lines().map(str::trim).find(|l| !l.is_empty()) { return Some(first.to_owned()); }
    if let Ok(b) = fs::read(paths.logs_dir.join("play.log")) && let Some(ver) = extract_version_from_text(&decode_text(&b).lines().take(60).collect::<Vec<_>>().join("\n")) { return Some(ver); }
    if paths.larp_exe.is_file() && let Ok(out) = hidden_cmd(&paths.larp_exe).arg("--version").output() && out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        return extract_version_from_text(&stdout).or_else(|| { let t = stdout.trim(); (!t.is_empty()).then(|| t.lines().next().unwrap_or(t).trim().to_owned()) });
    }
    None
}
fn extract_version_from_text(text: &str) -> Option<String> {
    let starts_ver = |s: &str| s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, 'v' | 'V'));
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let lower = line.to_ascii_lowercase();
        for (prefix, first_tok) in [("larp ", false), ("version ", true)] {
            if let Some(idx) = lower.find(prefix) {
                let rest = line[idx + prefix.len()..].trim();
                if starts_ver(rest) { return Some(if first_tok { rest.split_whitespace().next().unwrap_or(rest) } else { rest }.to_owned()); }
            }
        }
        for tok in line.split_whitespace() {
            let clean = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';'));
            if let Some(rest) = clean.strip_prefix(['v', 'V']) && rest.starts_with(|c: char| c.is_ascii_digit()) && rest.contains('.') { return Some(clean.to_owned()); }
        }
    }
    None
}
pub fn parse_gpu_vendor_output(output: &str) -> Option<PlatformTarget> {
    let lower = output.to_ascii_lowercase();
    let has_nv = ["nvidia", "geforce", "quadro", "rtx"].iter().any(|k| lower.contains(k));
    let has_amd = ["amd", "radeon", "advanced micro devices", "ati technologies"].iter().any(|k| lower.contains(k));
    match (has_nv, has_amd) { (true, false) => Some(PlatformTarget::WindowsNvidia), (false, true) => Some(PlatformTarget::WindowsAmd), _ => None }
}
pub fn detect_platform_target() -> PlatformTarget {
    if cfg!(target_os = "linux") { return PlatformTarget::LinuxProton; }
    #[cfg(windows)]
    if let Ok(out) = hidden_cmd("powershell").args(["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_VideoController | Select-Object Name, AdapterCompatibility | Format-List"]).stdin(Stdio::null()).output()
        && out.status.success() && let Some(target) = parse_gpu_vendor_output(&String::from_utf8_lossy(&out.stdout)) { return target; }
    PlatformTarget::Unknown
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum OsFilter { All, Windows, Linux }
impl OsFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::Windows, Self::Linux];
    pub fn label(self) -> &'static str { match self { Self::All => "All", Self::Windows => "Windows", Self::Linux => "Linux" } }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum GpuFilter { All, Nvidia, Amd, Intel }
impl GpuFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::Nvidia, Self::Amd, Self::Intel];
    pub fn label(self) -> &'static str { match self { Self::All => "All", Self::Nvidia => "NVIDIA", Self::Amd => "AMD", Self::Intel => "Intel" } }
}
pub fn asset_matches_filters(name: &str, os: OsFilter, gpu: GpuFilter) -> bool {
    let lower = name.to_ascii_lowercase();
    let os_ok = match os { OsFilter::All => true, OsFilter::Windows => lower.contains("windows") && !lower.contains("linux"), OsFilter::Linux => lower.contains("linux") || lower.contains("proton") || lower.contains("steamos") };
    let (is_amd, is_intel) = (lower.contains("amd") || lower.contains("radeon"), lower.contains("intel") || lower.contains("arc"));
    os_ok && match gpu { GpuFilter::All => true, GpuFilter::Amd => is_amd, GpuFilter::Intel => is_intel, GpuFilter::Nvidia => lower.contains("nvidia") || (!is_amd && !is_intel) }
}
pub fn recommend_asset(assets: &[ReleaseAsset], target: PlatformTarget) -> Option<usize> {
    let hint = target.asset_hint()?;
    assets.iter().position(|a| a.name.to_ascii_lowercase().ends_with(hint)).or_else(|| match target {
        PlatformTarget::WindowsNvidia => assets.iter().position(|a| a.name.to_ascii_lowercase().contains("nvidia") || asset_matches_filters(&a.name, OsFilter::Windows, GpuFilter::Nvidia)),
        PlatformTarget::WindowsAmd => assets.iter().position(|a| a.name.to_ascii_lowercase().contains("amd")),
        PlatformTarget::LinuxProton => assets.iter().position(|a| a.name.to_ascii_lowercase().contains("linux")),
        PlatformTarget::Unknown => None,
    })
}
pub fn validate_release_url(url: &str) -> Result<()> {
    let trimmed = url.trim();
    let Some(after) = trimmed.strip_prefix("https://") else { bail!("Release URL must use HTTPS: {trimmed}"); };
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() { bail!("Release URL is missing a host: {trimmed}"); }
    if authority.contains('@') { bail!("Release URL must not contain userinfo (@): {trimmed}"); }
    let host = match authority.rsplit_once(':') { Some((h, "443")) => h, Some((_, port)) => bail!("Release URL uses disallowed port '{port}': {trimmed}"), None => authority };
    if !ALLOWED_HOSTS.contains(&host.to_ascii_lowercase().as_str()) { bail!("Release URL host '{host}' is not on the official GitHub allowlist"); }
    Ok(())
}

#[derive(Debug)] enum JsonValue { Null, Bool(bool), Number(f64), String(String), Array(Vec<JsonValue>), Object(HashMap<String, JsonValue>) }
impl JsonValue {
    fn as_object(&self) -> Option<&HashMap<String, JsonValue>> { if let Self::Object(m) = self { Some(m) } else { None } }
    fn as_array(&self) -> Option<&[JsonValue]> { if let Self::Array(a) = self { Some(a) } else { None } }
    fn as_str(&self) -> Option<&str> { if let Self::String(s) = self { Some(s) } else { None } }
    fn as_bool(&self) -> Option<bool> { if let Self::Bool(b) = self { Some(*b) } else { None } }
    fn as_u64(&self) -> Option<u64> { match self { Self::Number(n) if *n >= 0.0 => Some(*n as u64), _ => None } }
}
struct JsonParser<'a> { bytes: &'a [u8], pos: usize }
impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self { Self { bytes: input.as_bytes(), pos: 0 } }
    fn skip_ws(&mut self) { while self.bytes.get(self.pos).is_some_and(u8::is_ascii_whitespace) { self.pos += 1; } }
    fn peek(&mut self) -> Option<u8> { self.skip_ws(); self.bytes.get(self.pos).copied() }
    fn parse_value(&mut self) -> Result<JsonValue> {
        match self.peek() {
            Some(b'{') => {
                let mut map = HashMap::new();
                self.parse_delimited(b'}', "object", |p| { p.skip_ws(); let k = p.parse_string()?; if p.peek() != Some(b':') { bail!("Expected ':' after JSON object key '{k}'"); } p.pos += 1; map.insert(k, p.parse_value()?); Ok(()) })?;
                Ok(JsonValue::Object(map))
            }
            Some(b'[') => { let mut items = Vec::new(); self.parse_delimited(b']', "array", |p| { items.push(p.parse_value()?); Ok(()) })?; Ok(JsonValue::Array(items)) }
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.parse_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", JsonValue::Bool(false)),
            Some(b'n') => self.parse_literal(b"null", JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            other => bail!("Unexpected token in JSON at byte {}: {other:?}", self.pos),
        }
    }
    fn parse_literal(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) { self.pos += lit.len(); Ok(val) } else { bail!("Invalid JSON literal at byte {}", self.pos) }
    }
    fn parse_number(&mut self) -> Result<JsonValue> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') { self.pos += 1; }
        while self.bytes.get(self.pos).is_some_and(|b| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) { self.pos += 1; }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).context("invalid UTF-8 in JSON number")?;
        Ok(JsonValue::Number(s.parse().with_context(|| format!("invalid JSON number: {s}"))?))
    }
    fn parse_hex4(&mut self) -> Result<u16> {
        let hex = std::str::from_utf8(self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| anyhow!("Truncated \\u escape in JSON string"))?).context("invalid UTF-8 in \\u escape")?;
        self.pos += 4;
        u16::from_str_radix(hex, 16).with_context(|| format!("invalid hex in \\u{hex}"))
    }
    fn parse_string(&mut self) -> Result<String> {
        if self.bytes.get(self.pos) != Some(&b'"') { bail!("Expected '\"' at byte {}", self.pos); }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let &esc = self.bytes.get(self.pos).ok_or_else(|| anyhow!("Truncated escape in JSON string"))?;
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => out.push(esc as char),
                        b'b' => out.push('\u{0008}'), b'f' => out.push('\u{000C}'), b'n' => out.push('\n'), b'r' => out.push('\r'), b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                (self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")).then(|| { self.pos += 2; self.parse_hex4().map(|lo| char::from_u32(0x10000 + (((code as u32 - 0xD800) << 10) | (lo as u32 - 0xDC00)))) }).transpose()?.flatten()
                            } else { char::from_u32(code as u32) };
                            if let Some(ch) = ch { out.push(ch); }
                        }
                        other => bail!("Invalid JSON escape \\{}", other as char),
                    }
                }
                _ => {
                    let start = self.pos - 1;
                    let s = std::str::from_utf8(&self.bytes[start..]).or_else(|e| std::str::from_utf8(&self.bytes[start..start + e.valid_up_to()])).context("invalid UTF-8 in JSON string")?;
                    let ch = s.chars().next().ok_or_else(|| anyhow!("empty char"))?;
                    out.push(ch); self.pos = start + ch.len_utf8();
                }
            }
        }
        bail!("Unterminated JSON string");
    }
    fn parse_delimited(&mut self, close: u8, kind: &str, mut item: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        self.pos += 1;
        if self.peek() == Some(close) { self.pos += 1; return Ok(()); }
        loop {
            item(self)?;
            match self.peek() { Some(b',') => self.pos += 1, Some(b) if b == close => { self.pos += 1; return Ok(()); } other => bail!("Expected ',' or '{}' in JSON {kind}, got {other:?}", close as char) }
        }
    }
}

pub fn parse_releases_json(json: &str) -> Result<Vec<ReleaseInfo>> {
    let root = JsonParser::new(json).parse_value().context("failed to parse GitHub releases JSON")?;
    let items = root.as_array().ok_or_else(|| anyhow!("GitHub releases JSON root is not an array"))?;
    let str_f = |o: &HashMap<String, JsonValue>, k| o.get(k).and_then(JsonValue::as_str).unwrap_or_default().to_owned();
    let mut releases = Vec::with_capacity(items.len());
    for obj in items.iter().filter_map(JsonValue::as_object) {
        if obj.get("draft").and_then(JsonValue::as_bool).unwrap_or(false) { continue; }
        let Some(tag_name) = obj.get("tag_name").and_then(JsonValue::as_str) else { continue };
        let assets = obj.get("assets").and_then(JsonValue::as_array).into_iter().flatten().filter_map(JsonValue::as_object).filter_map(|a| {
            let (name, url) = (a.get("name")?.as_str()?, a.get("browser_download_url")?.as_str()?);
            (name.to_ascii_lowercase().ends_with("-update.zip") && validate_release_url(url).is_ok()).then(|| ReleaseAsset { name: name.to_owned(), download_url: url.to_owned(), size: a.get("size").and_then(JsonValue::as_u64).unwrap_or(0) })
        }).collect();
        let name = obj.get("name").and_then(JsonValue::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(tag_name).to_owned();
        releases.push(ReleaseInfo { tag_name: tag_name.to_owned(), name, published_at: str_f(obj, "published_at"), prerelease: obj.get("prerelease").and_then(JsonValue::as_bool).unwrap_or(false), body: str_f(obj, "body"), html_url: str_f(obj, "html_url"), assets });
    }
    Ok(releases)
}

#[derive(Debug)] struct HttpResponseHead { status: u16, location: Option<String>, content_length: Option<u64> }
enum DownloadSink<'a> { Memory(&'a mut Vec<u8>), File(&'a mut File) }

fn parse_http_head(raw_headers: &[u8]) -> Result<HttpResponseHead> {
    let text = String::from_utf8_lossy(raw_headers);
    let mut lines = text.lines();
    let status_line = lines.next().ok_or_else(|| anyhow!("Empty HTTP response headers"))?;
    let status = status_line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("Malformed HTTP status line: {status_line:?}"))?;
    let (mut location, mut content_length) = (None, None);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        let (key, val) = (k.trim(), v.trim());
        if key.eq_ignore_ascii_case("location") { location = Some(val.to_owned()); } else if key.eq_ignore_ascii_case("content-length") { content_length = val.parse().ok(); }
    }
    Ok(HttpResponseHead { status, location, content_length })
}
fn read_bounded_http_stream(
    reader: &mut impl Read, max_bytes: u64, progress_name: Option<&str>, fallback_total: Option<u64>,
    mut sink: DownloadSink<'_>, on_progress: &mut impl FnMut(UpdateProgress),
) -> Result<(HttpResponseHead, u64)> {
    let (mut raw, mut buf, mut head, mut written) = (Vec::new(), [0u8; 64 * 1024], None::<HttpResponseHead>, 0u64);
    let mut push_chunk = |chunk: &[u8], h: &HttpResponseHead, written: &mut u64| -> Result<()> {
        if chunk.is_empty() { return Ok(()); }
        let next = written.checked_add(chunk.len() as u64).filter(|&n| n <= max_bytes).ok_or_else(|| anyhow!("HTTP response body exceeds maximum allowed size of {max_bytes} bytes"))?;
        if (200..300).contains(&h.status) {
            match &mut sink { DownloadSink::Memory(v) => v.extend_from_slice(chunk), DownloadSink::File(f) => f.write_all(chunk).context("failed writing downloaded update chunk")? }
        }
        *written = next; Ok(())
    };
    loop {
        let n = reader.read(&mut buf).context("failed reading HTTP response stream")?;
        if n == 0 { break; }
        if head.is_none() {
            if raw.len().saturating_add(n) > MAX_HTTP_HEADER_BYTES { bail!("HTTP response headers exceed {MAX_HTTP_HEADER_BYTES} bytes"); }
            raw.extend_from_slice(&buf[..n]);
            let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let parsed = parse_http_head(&raw[..split])?;
            if let Some(cl) = parsed.content_length && cl > max_bytes { bail!("HTTP Content-Length {cl} bytes exceeds limit of {max_bytes} bytes"); }
            push_chunk(&raw[split + 4..], &parsed, &mut written)?;
            raw.clear(); head = Some(parsed);
        } else if let Some(h) = &head { push_chunk(&buf[..n], h, &mut written)?; }
        if let (Some(name), Some(h)) = (progress_name, &head) && (200..300).contains(&h.status) {
            on_progress(UpdateProgress { stage: UpdateStage::Downloading, downloaded_bytes: written, total_bytes: h.content_length.or(fallback_total), files_extracted: 0, total_files: 0, current_file: name.to_owned() });
        }
    }
    Ok((head.ok_or_else(|| anyhow!("Incomplete HTTP response"))?, written))
}
fn curl_get_once(url: &str, extra_headers: &[&str], max_bytes: u64, progress_name: Option<&str>, fallback_total: Option<u64>, sink: DownloadSink<'_>, on_progress: &mut impl FnMut(UpdateProgress)) -> Result<(HttpResponseHead, u64)> {
    validate_release_url(url)?;
    let mut cmd = hidden_cmd(CURL_BIN);
    cmd.args(["-sS", "-i", "--proto", "=https", "--max-redirs", "0", "--connect-timeout", "15", "--max-time", "180", "-A", USER_AGENT]);
    for h in extra_headers { cmd.args(["-H", h]); }
    let mut child = cmd.arg(url).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().with_context(|| format!("failed to spawn {CURL_BIN}"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("curl stdout pipe unavailable"))?;
    let res = read_bounded_http_stream(&mut stdout, max_bytes, progress_name, fallback_total, sink, on_progress);
    if res.is_err() { let _ = child.kill(); let _ = child.wait(); return res; }
    let out = child.wait_with_output().context("failed waiting for curl")?;
    if !out.status.success() { bail!("HTTPS request failed: {}", String::from_utf8_lossy(&out.stderr).trim()); }
    res
}
pub fn fetch_releases() -> Result<Vec<ReleaseInfo>> {
    let mut body = Vec::new();
    let (head, _) = curl_get_once(RELEASES_API_URL, &["Accept: application/vnd.github+json"], MAX_API_JSON_BYTES, None, None, DownloadSink::Memory(&mut body), &mut |_| {})?;
    if !(200..300).contains(&head.status) { bail!("GitHub Releases API returned HTTP {}", head.status); }
    parse_releases_json(&String::from_utf8(body).context("GitHub Releases API response is not valid UTF-8")?)
}
pub fn download_asset_to_file(asset: &ReleaseAsset, dest_path: &Path, max_bytes: u64, mut on_progress: impl FnMut(UpdateProgress)) -> Result<u64> {
    validate_release_url(&asset.download_url)?;
    if asset.size > max_bytes { bail!("Release asset {} declares size {} bytes, exceeding limit of {max_bytes} bytes", asset.name, asset.size); }
    ensure_parent(dest_path, "download staging directory")?;
    let (mut current_url, fallback_total) = (asset.download_url.clone(), (asset.size > 0).then_some(asset.size));
    for hop in 0..=MAX_REDIRECTS {
        let mut file = File::create(dest_path).with_context(|| format!("failed to create staged archive {}", dest_path.display()))?;
        let (head, written) = curl_get_once(&current_url, &[], max_bytes, Some(&asset.name), fallback_total, DownloadSink::File(&mut file), &mut on_progress)?;
        drop(file);
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let _ = fs::remove_file(dest_path);
            if hop == MAX_REDIRECTS { bail!("Too many redirects while downloading {}", asset.name); }
            let loc = head.location.ok_or_else(|| anyhow!("Redirect HTTP {} missing Location", head.status))?;
            validate_release_url(&loc)?; current_url = loc; continue;
        }
        if !(200..300).contains(&head.status) { let _ = fs::remove_file(dest_path); bail!("Download of {} failed with HTTP {}", asset.name, head.status); }
        return Ok(written);
    }
    bail!("Too many redirects while downloading {}", asset.name);
}
pub fn download_asset(asset: &ReleaseAsset, on_progress: impl FnMut(UpdateProgress)) -> Result<Vec<u8>> {
    let staging = StagingDirGuard::create_in(&std::env::temp_dir())?;
    let p = staging.0.join("asset.zip");
    download_asset_to_file(asset, &p, MAX_DOWNLOAD_BYTES, on_progress)?;
    fs::read(&p).with_context(|| format!("failed reading staged archive {}", p.display()))
}

pub fn parse_tasklist_has_larp(output: &str) -> bool {
    output.lines().map(str::trim).filter(|l| !l.is_empty()).any(|line| {
        line.split(',').next().unwrap_or("").trim().trim_matches('"').eq_ignore_ascii_case("larp.exe") || line.split_whitespace().next().is_some_and(|t| t.eq_ignore_ascii_case("larp.exe"))
    })
}
pub fn is_larp_exe_locked(root: &Path) -> bool {
    let larp_exe = root.join("bin").join("larp.exe");
    if !larp_exe.is_file() { return false; }
    #[cfg(windows)] { use std::os::windows::fs::OpenOptionsExt; fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&larp_exe).is_err() }
    #[cfg(not(windows))] { fs::OpenOptions::new().write(true).open(&larp_exe).is_err() }
}
pub fn is_larp_running_or_locked(root: &Path) -> bool {
    if is_larp_exe_locked(root) { return true; }
    #[cfg(windows)]
    if let Ok(out) = hidden_cmd("tasklist").args(["/FI", "IMAGENAME eq larp.exe", "/NH"]).stdin(Stdio::null()).output() && out.status.success() && parse_tasklist_has_larp(&String::from_utf8_lossy(&out.stdout)) { return true; }
    false
}
pub fn ensure_larp_not_running(root: &Path, game_running: bool) -> Result<()> {
    if game_running || is_larp_running_or_locked(root) { bail!("Cannot install update while LarpCity (larp.exe) is running or locked. Close the game first."); }
    Ok(())
}
pub fn install_update(paths: &LarpPaths, asset: &ReleaseAsset, game_running: bool, mut on_progress: impl FnMut(UpdateProgress)) -> Result<InstallSummary> {
    ensure_larp_not_running(&paths.root, game_running)?;
    let staging = StagingDirGuard::create_in(&std::env::temp_dir())?;
    let archive_path = staging.0.join("download.zip");
    download_asset_to_file(asset, &archive_path, MAX_DOWNLOAD_BYTES, &mut on_progress)?;
    let mut archive_file = File::open(&archive_path).with_context(|| format!("failed opening staged archive {}", archive_path.display()))?;
    let summary = extract_update_zip_reader(&mut archive_file, &paths.root, &staging.0, game_running, on_progress)?;
    drop(archive_file); let _ = fs::remove_file(&archive_path);
    Ok(summary)
}
pub fn install_release(paths: &LarpPaths, release_tag: &str, asset: &ReleaseAsset, game_running: bool, on_progress: impl FnMut(UpdateProgress)) -> Result<InstallSummary> {
    let summary = install_update(paths, asset, game_running, on_progress)?;
    save_installed_release_tag(&paths.root, release_tag)?;
    Ok(summary)
}

pub fn validate_zip_entry_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() { bail!("ZIP entry has an empty path"); }
    if raw.contains('\0') { bail!("ZIP entry path contains NUL byte: {raw:?}"); }
    if raw.starts_with(['/', '\\']) { bail!("ZIP entry path must be relative (leading slash/UNC): {raw:?}"); }
    if raw.contains(':') { bail!("ZIP entry path contains drive prefix or NTFS alternate data stream: {raw:?}"); }
    let mut out = PathBuf::new();
    for seg in raw.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".") { if seg == ".." { bail!("ZIP entry path contains parent traversal '..': {raw:?}"); } out.push(seg); }
    if out.as_os_str().is_empty() { bail!("ZIP entry path resolves to empty path: {raw:?}"); }
    Ok(out)
}
pub fn is_protected_user_path(rel: &Path) -> bool {
    let mut comps = rel.components();
    let Some(first) = comps.next() else { return false };
    let first_lower = first.as_os_str().to_string_lossy().to_ascii_lowercase();
    matches!(first_lower.as_str(), "data" | "cache") || (comps.next().is_none() && matches!(first_lower.as_str(), "options.ini" | "controls.ini" | "game_dir.txt" | "game-dir.txt" | "launcher_prefs.ini"))
}

struct ZipEntry { path: PathBuf, is_dir: bool, compression_method: u16, compressed_size: u64, uncompressed_size: u64, local_header_offset: u64 }
fn le_u16(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
fn le_u32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) }

fn validate_unique_zip_paths<'a>(entries: impl IntoIterator<Item = (&'a Path, bool)>) -> Result<()> {
    let (mut seen_files, mut seen_dirs) = (HashSet::<String>::new(), HashSet::<String>::new());
    for (path, is_dir) in entries {
        let parts: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).collect();
        let mut prefix = String::new();
        for (idx, part) in parts.iter().enumerate() {
            if idx > 0 { prefix.push('/'); }
            prefix.push_str(part);
            if idx + 1 < parts.len() || is_dir {
                if seen_files.contains(&prefix) { bail!("ZIP archive has file/directory collision at {:?}", path.display()); }
                seen_dirs.insert(prefix.clone());
            } else {
                if seen_files.contains(&prefix) { bail!("ZIP archive contains duplicate destination path {:?}", path.display()); }
                if seen_dirs.contains(&prefix) { bail!("ZIP archive has file/directory collision at {:?}", path.display()); }
                seen_files.insert(prefix.clone());
            }
        }
    }
    Ok(())
}
fn parse_zip_entries(reader: &mut (impl Read + Seek)) -> Result<Vec<ZipEntry>> {
    let archive_len = reader.seek(SeekFrom::End(0)).context("failed seeking ZIP archive")?;
    if archive_len < 22 { bail!("Archive is too small to be a valid ZIP file"); }
    let tail_len = archive_len.min(22 + 65_535) as usize;
    reader.seek(SeekFrom::Start(archive_len - tail_len as u64)).context("failed seeking ZIP tail")?;
    let mut tail = vec![0u8; tail_len];
    reader.read_exact(&mut tail).context("failed reading ZIP tail")?;
    let eocd = (0..=tail_len - 22).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4B, 0x05, 0x06]).ok_or_else(|| anyhow!("ZIP End of Central Directory record not found"))?;
    let (total, cd_size, cd_offset) = (le_u16(&tail, eocd + 10) as usize, u64::from(le_u32(&tail, eocd + 12)), u64::from(le_u32(&tail, eocd + 16)));
    if cd_offset.checked_add(cd_size).is_none_or(|end| end > archive_len) { bail!("ZIP Central Directory extends past end of archive"); }
    if cd_size > MAX_ZIP_ENTRY_BYTES { bail!("ZIP Central Directory size {cd_size} bytes exceeds limit"); }
    reader.seek(SeekFrom::Start(cd_offset)).context("failed seeking ZIP Central Directory")?;
    let mut cd = vec![0u8; cd_size as usize];
    reader.read_exact(&mut cd).context("failed reading ZIP Central Directory")?;
    let (mut entries, mut total_uncomp, mut pos) = (Vec::with_capacity(total), 0u64, 0usize);
    for _ in 0..total {
        if pos + 46 > cd.len() || cd[pos..pos + 4] != [0x50, 0x4B, 0x01, 0x02] { bail!("Invalid ZIP Central Directory header at offset {pos}"); }
        let (ver_by, method) = (le_u16(&cd, pos + 4), le_u16(&cd, pos + 10));
        let (comp_sz, uncomp_sz) = (u64::from(le_u32(&cd, pos + 20)), u64::from(le_u32(&cd, pos + 24)));
        let (name_len, extra_len, comment_len) = (le_u16(&cd, pos + 28) as usize, le_u16(&cd, pos + 30) as usize, le_u16(&cd, pos + 32) as usize);
        let (ext_attr, lfh_off, name_end) = (le_u32(&cd, pos + 38), u64::from(le_u32(&cd, pos + 42)), pos + 46 + name_len);
        if name_end + extra_len + comment_len > cd.len() { bail!("ZIP Central Directory entry truncated at offset {pos}"); }
        let raw_name = std::str::from_utf8(&cd[pos + 46..name_end]).context("ZIP entry filename is not valid UTF-8")?;
        let (host_os, unix_mode) = (ver_by >> 8, ext_attr >> 16);
        if (host_os == 3 || unix_mode != 0) && (unix_mode & 0o170_000) == 0o120_000 { bail!("ZIP entry is a symlink and is rejected for safety: {raw_name:?}"); }
        if uncomp_sz > MAX_ZIP_ENTRY_BYTES { bail!("ZIP entry {raw_name:?} declares uncompressed size {uncomp_sz} bytes, exceeding limit of {MAX_ZIP_ENTRY_BYTES}"); }
        total_uncomp = total_uncomp.checked_add(uncomp_sz).filter(|&s| s <= MAX_ZIP_TOTAL_BYTES).ok_or_else(|| anyhow!("ZIP total uncompressed size exceeds limit of {MAX_ZIP_TOTAL_BYTES} bytes"))?;
        entries.push(ZipEntry { path: validate_zip_entry_path(raw_name)?, is_dir: raw_name.ends_with(['/', '\\']), compression_method: method, compressed_size: comp_sz, uncompressed_size: uncomp_sz, local_header_offset: lfh_off });
        pos = name_end + extra_len + comment_len;
    }
    validate_unique_zip_paths(entries.iter().map(|e| (e.path.as_path(), e.is_dir)))?;
    Ok(entries)
}
fn detect_single_top_level_wrapper(entries: &[ZipEntry]) -> Option<String> {
    let mut wrapper: Option<String> = None;
    for entry in entries {
        let mut comps = entry.path.components();
        let first = comps.next()?.as_os_str().to_str()?.to_owned();
        if comps.next().is_none() && !entry.is_dir { return None; }
        match &wrapper { None => wrapper = Some(first), Some(ex) if ex.eq_ignore_ascii_case(&first) => {} Some(_) => return None }
    }
    wrapper
}
fn extract_zip_entry_to_file(reader: &mut (impl Read + Seek), archive_len: u64, entry: &ZipEntry, dest: &Path) -> Result<()> {
    if entry.uncompressed_size > MAX_ZIP_ENTRY_BYTES { bail!("ZIP entry {} exceeds max uncompressed size of {MAX_ZIP_ENTRY_BYTES} bytes", entry.path.display()); }
    let off = entry.local_header_offset;
    if off.saturating_add(30) > archive_len { bail!("Invalid ZIP local file header for {}", entry.path.display()); }
    reader.seek(SeekFrom::Start(off)).context("failed seeking ZIP local header")?;
    let mut lfh = [0u8; 30];
    reader.read_exact(&mut lfh).context("failed reading ZIP local header")?;
    if lfh[..4] != [0x50, 0x4B, 0x03, 0x04] { bail!("Invalid ZIP local file header for {}", entry.path.display()); }
    let lfh_uncomp = u64::from(le_u32(&lfh, 22));
    if lfh_uncomp > MAX_ZIP_ENTRY_BYTES { bail!("ZIP local header for {} declares uncompressed size {lfh_uncomp} bytes, exceeding limit of {MAX_ZIP_ENTRY_BYTES}", entry.path.display()); }
    let data_start = off + 30 + u64::from(le_u16(&lfh, 26)) + u64::from(le_u16(&lfh, 28));
    if data_start.checked_add(entry.compressed_size).is_none_or(|end| end > archive_len) { bail!("ZIP entry data extends past end of archive for {}", entry.path.display()); }
    reader.seek(SeekFrom::Start(data_start)).context("failed seeking ZIP entry payload")?;
    let mut out_file = File::create(dest).with_context(|| format!("failed to create staged file {}", dest.display()))?;
    match entry.compression_method {
        0 => {
            if entry.compressed_size != entry.uncompressed_size || entry.compressed_size > MAX_ZIP_ENTRY_BYTES { bail!("Stored ZIP entry {} has invalid sizes (compressed={}, uncompressed={})", entry.path.display(), entry.compressed_size, entry.uncompressed_size); }
            let copied = std::io::copy(&mut reader.take(entry.compressed_size), &mut out_file).with_context(|| format!("failed streaming stored entry {}", entry.path.display()))?;
            if copied != entry.compressed_size { bail!("Truncated stored ZIP entry {}", entry.path.display()); }
            Ok(())
        }
        8 => {
            let (limit, mut inflate) = (entry.uncompressed_size.min(MAX_ZIP_ENTRY_BYTES), zlib_rs::Inflate::new(false, 15));
            let (mut in_buf, mut out_buf) = ([0u8; 64 * 1024], [0u8; 64 * 1024]);
            let (mut remaining_in, mut in_pos, mut in_len, mut written) = (entry.compressed_size, 0usize, 0usize, 0u64);
            loop {
                if in_pos == in_len && remaining_in > 0 {
                    let to_read = (remaining_in as usize).min(in_buf.len());
                    let n = reader.read(&mut in_buf[..to_read]).with_context(|| format!("failed reading deflate payload for {}", entry.path.display()))?;
                    if n == 0 { bail!("Unexpected EOF in deflate stream for {}", entry.path.display()); }
                    in_pos = 0; in_len = n; remaining_in -= n as u64;
                }
                let (b_in, b_out) = (inflate.total_in(), inflate.total_out());
                let status = inflate.decompress(&in_buf[in_pos..in_len], &mut out_buf, zlib_rs::InflateFlush::NoFlush).map_err(|e| anyhow!("Failed to deflate-decompress {} (zlib-rs error: {e:?})", entry.path.display()))?;
                in_pos += (inflate.total_in() - b_in) as usize;
                let produced = (inflate.total_out() - b_out) as usize;
                written = written.checked_add(produced as u64).filter(|&w| w <= limit).ok_or_else(|| anyhow!("ZIP entry {} decompressed output exceeds limit of {limit} bytes", entry.path.display()))?;
                if produced > 0 { out_file.write_all(&out_buf[..produced]).with_context(|| format!("failed writing staged file {}", dest.display()))?; }
                match status { zlib_rs::Status::StreamEnd => break, zlib_rs::Status::Ok | zlib_rs::Status::BufError if produced > 0 || in_pos < in_len || remaining_in > 0 => {} other => bail!("Incomplete deflate stream for {} ({other:?})", entry.path.display()) }
            }
            Ok(())
        }
        other => bail!("Unsupported ZIP compression method {other} for {}", entry.path.display()),
    }
}

static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);
struct StagingDirGuard(PathBuf);
impl StagingDirGuard {
    fn create_in(parent: &Path) -> Result<Self> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = parent.join(format!(".larp_update_staging_{}_{nanos}_{}", std::process::id(), STAGING_SEQ.fetch_add(1, Ordering::Relaxed)));
        ensure_dir(&path, "update staging directory")?; Ok(Self(path))
    }
}
impl Drop for StagingDirGuard { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
fn is_launcher_exe_path(rel_path: &Path) -> bool { rel_path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("LarpLauncher.exe")) }
pub fn extract_update_zip(zip_bytes: &[u8], root: &Path, game_running: bool, on_progress: impl FnMut(UpdateProgress)) -> Result<InstallSummary> { extract_update_zip_with_staging_parent(zip_bytes, root, &std::env::temp_dir(), game_running, on_progress) }

struct RollbackRecord { dest: PathBuf, backup: Option<PathBuf> }
fn rollback_committed_files(journal: Vec<RollbackRecord>) {
    for rec in journal.into_iter().rev() {
        let _ = fs::remove_file(&rec.dest);
        if let Some(backup) = rec.backup {
            if let Some(parent) = rec.dest.parent() { let _ = fs::create_dir_all(parent); }
            if fs::rename(&backup, &rec.dest).is_err() { let _ = fs::copy(&backup, &rec.dest); }
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn commit_staged_files_with<F>(
    staged_root: &Path, backup_root: &Path, root: &Path, staged_dirs: &[PathBuf], staged_files: &[PathBuf],
    files_skipped_protected: usize, total_files: usize, mut copy_fn: F, on_progress: &mut impl FnMut(UpdateProgress),
) -> Result<InstallSummary> where F: FnMut(&Path, &Path, &Path) -> Result<()> {
    ensure_dir(root, "root directory")?; ensure_dir(backup_root, "rollback backup directory")?;
    for rel_dir in staged_dirs { ensure_dir(&root.join(rel_dir), "directory")?; }
    let (launcher_files, regular_files): (Vec<&PathBuf>, Vec<&PathBuf>) = staged_files.iter().partition(|p| is_launcher_exe_path(p));
    let (mut files_written, mut self_updated, mut processed, mut journal) = (0usize, false, files_skipped_protected, Vec::with_capacity(staged_files.len()));
    let commit_res: Result<()> = (|| {
        for rel_path in regular_files.into_iter().chain(launcher_files) {
            let (src, dest) = (staged_root.join(rel_path), root.join(rel_path));
            ensure_parent(&dest, "directory")?;
            let backup = if dest.exists() {
                let bkp = backup_root.join(rel_path);
                ensure_parent(&bkp, "rollback backup directory")?;
                if is_launcher_exe_path(rel_path) {
                    let old_path = dest.with_extension("exe.old"); let _ = fs::remove_file(&old_path);
                    fs::rename(&dest, &old_path).with_context(|| format!("failed to rename running launcher {} to {}", dest.display(), old_path.display()))?;
                    self_updated = true; Some(old_path)
                } else { fs::copy(&dest, &bkp).with_context(|| format!("failed to back up {} before overwrite", dest.display()))?; Some(bkp) }
            } else { None };
            journal.push(RollbackRecord { dest: dest.clone(), backup });
            copy_fn(rel_path, &src, &dest)?; let _ = File::open(&dest);
            files_written += 1; processed += 1;
            on_progress(UpdateProgress::extracting(UpdateStage::Extracting, processed, total_files, rel_path.to_string_lossy().into_owned()));
        }
        Ok(())
    })();
    if let Err(err) = commit_res { rollback_committed_files(journal); return Err(err); }
    on_progress(UpdateProgress::extracting(UpdateStage::Complete, processed, total_files, String::new()));
    Ok(InstallSummary { files_written, files_skipped_protected, self_updated })
}
fn extract_update_zip_reader(reader: &mut (impl Read + Seek), root: &Path, staging_dir: &Path, game_running: bool, mut on_progress: impl FnMut(UpdateProgress)) -> Result<InstallSummary> {
    ensure_larp_not_running(root, game_running)?;
    let archive_len = reader.seek(SeekFrom::End(0)).context("failed seeking ZIP archive")?;
    let entries = parse_zip_entries(reader)?;
    if entries.is_empty() { bail!("Update archive is empty"); }
    let wrapper = detect_single_top_level_wrapper(&entries);
    let resolved: Vec<(&ZipEntry, PathBuf)> = entries.iter().filter_map(|e| {
        let rel = match &wrapper { Some(p) => match e.path.strip_prefix(p) { Ok(s) if !s.as_os_str().is_empty() => s.to_path_buf(), _ => return None }, None => e.path.clone() };
        Some((e, rel))
    }).collect();
    validate_unique_zip_paths(resolved.iter().map(|(e, p)| (p.as_path(), e.is_dir)))?;
    let (files_root, backup_root) = (staging_dir.join("files"), staging_dir.join("rollback"));
    ensure_dir(&files_root, "staging files directory")?;
    let total_files = entries.iter().filter(|e| !e.is_dir).count();
    on_progress(UpdateProgress::extracting(UpdateStage::Extracting, 0, total_files, String::new()));
    let (mut staged_dirs, mut staged_files, mut files_skipped_protected) = (Vec::new(), Vec::new(), 0usize);
    for (entry, rel_path) in resolved {
        if is_protected_user_path(&rel_path) { files_skipped_protected += usize::from(!entry.is_dir); continue; }
        let staged_dest = files_root.join(&rel_path);
        if entry.is_dir { ensure_dir(&staged_dest, "staging directory")?; staged_dirs.push(rel_path); continue; }
        ensure_parent(&staged_dest, "staging directory")?;
        extract_zip_entry_to_file(reader, archive_len, entry, &staged_dest)?;
        staged_files.push(rel_path);
    }
    ensure_larp_not_running(root, game_running)?;
    commit_staged_files_with(&files_root, &backup_root, root, &staged_dirs, &staged_files, files_skipped_protected, total_files,
        |_, src, dest| { fs::copy(src, dest).with_context(|| format!("failed to write updated file {}", dest.display()))?; Ok(()) }, &mut on_progress)
}
fn extract_update_zip_with_staging_parent(zip_bytes: &[u8], root: &Path, staging_parent: &Path, game_running: bool, on_progress: impl FnMut(UpdateProgress)) -> Result<InstallSummary> {
    let staging = StagingDirGuard::create_in(staging_parent)?;
    extract_update_zip_reader(&mut Cursor::new(zip_bytes), root, &staging.0, game_running, on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("larp-launcher-updater-{tag}-{}-{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos(), STAGING_SEQ.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&dir).unwrap(); Self(dir)
        }
        fn path(&self) -> &Path { &self.0 }
        fn write(&self, rel: &str, data: &[u8]) -> PathBuf { let p = self.0.join(rel); if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); } fs::write(&p, data).unwrap(); p }
        fn read(&self, rel: &str) -> Vec<u8> { fs::read(self.0.join(rel)).unwrap() }
    }
    impl Drop for TempDir { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    struct TestZipBuilder { buf: Vec<u8>, cd: Vec<u8>, count: u16 }
    impl TestZipBuilder {
        fn new() -> Self { Self { buf: Vec::new(), cd: Vec::new(), count: 0 } }
        fn u16s(v: &mut Vec<u8>, xs: &[u16]) { for x in xs { v.extend_from_slice(&x.to_le_bytes()); } }
        fn u32s(v: &mut Vec<u8>, xs: &[u32]) { for x in xs { v.extend_from_slice(&x.to_le_bytes()); } }
        fn add_raw(&mut self, name: &str, data: &[u8], uncomp: u32, method: u16, attr: u32) -> &mut Self {
            let (off, nb, comp) = (self.buf.len() as u32, name.as_bytes(), data.len() as u32);
            self.buf.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]); Self::u16s(&mut self.buf, &[20, 0, method, 0, 0]); Self::u32s(&mut self.buf, &[0, comp, uncomp]);
            Self::u16s(&mut self.buf, &[nb.len() as u16, 0]); self.buf.extend_from_slice(nb); self.buf.extend_from_slice(data);
            self.cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]); Self::u16s(&mut self.cd, &[0x031E, 20, 0, method, 0, 0]); Self::u32s(&mut self.cd, &[0, comp, uncomp]);
            Self::u16s(&mut self.cd, &[nb.len() as u16, 0, 0, 0, 0]); Self::u32s(&mut self.cd, &[attr, off]); self.cd.extend_from_slice(nb); self.count += 1; self
        }
        fn file(&mut self, name: &str, data: &[u8]) -> &mut Self { self.add_raw(name, data, data.len() as u32, 0, 0o100_644 << 16) }
        fn dir(&mut self, name: &str) -> &mut Self { self.add_raw(name, b"", 0, 0, 0o040_755 << 16) }
        fn symlink(&mut self, name: &str, target: &str) -> &mut Self { self.add_raw(name, target.as_bytes(), target.len() as u32, 0, 0o120_777 << 16) }
        fn corrupt_deflate(&mut self, name: &str) -> &mut Self { self.add_raw(name, &[0xFF; 4], 64, 8, 0o100_644 << 16) }
        fn finish(&mut self) -> Vec<u8> {
            let (cd_off, cd_sz) = (self.buf.len() as u32, self.cd.len() as u32);
            self.buf.extend_from_slice(&self.cd); self.buf.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
            Self::u16s(&mut self.buf, &[0, 0, self.count, self.count]); Self::u32s(&mut self.buf, &[cd_sz, cd_off]); Self::u16s(&mut self.buf, &[0]); std::mem::take(&mut self.buf)
        }
    }

    #[test] fn url_allowlist_accepts_official_github_https_and_rejects_others() {
        for ok in ["https://api.github.com/repos/larpcity/larp/releases", "https://github.com/larpcity/larp/releases/download/v1.0/windows-nvidia-UPDATE.zip", "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123", "https://release-assets.githubusercontent.com/asset/456", "https://codeload.github.com/larpcity/larp/zip/main", "https://github.com:443/larpcity/larp"] { assert!(validate_release_url(ok).is_ok(), "should accept {ok}"); }
        for bad in ["http://github.com/larpcity/larp/releases", "https://evil.com/windows-nvidia-UPDATE.zip", "https://github.com.evil.com/release.zip", "https://notgithub.com/release.zip", "https://github.com@evil.com/release.zip", "https://github.com:8443/larpcity/larp", "file:///C:/Windows/System32/cmd.exe"] { assert!(validate_release_url(bad).is_err(), "should reject {bad}"); }
    }
    #[test] fn zip_slip_and_unsafe_paths_are_rejected() {
        for bad in ["../evil.exe", "bin/../../evil.exe", "/etc/passwd", "\\Windows\\System32\\evil.dll", "C:\\Windows\\evil.exe", "\\\\server\\share\\evil.exe", "bin/larp.exe:hidden_stream", "bin/larp\0.exe"] { assert!(validate_zip_entry_path(bad).is_err(), "should reject {bad:?}"); }
        assert!(extract_update_zip(&TestZipBuilder::new().symlink("bin/link", "../secret").finish(), TempDir::new("symlink").path(), false, |_| {}).unwrap_err().to_string().contains("symlink"));
    }
    #[test] fn folder_merging_and_single_wrapper_stripping_and_self_update() {
        let root = TempDir::new("merge");
        fs::create_dir_all(root.path().join("bin/dlss")).unwrap();
        for (p, b) in [("bin/larp.exe", &b"old-binary"[..]), ("bin/keep-extra.txt", b"keep-me"), ("LarpLauncher.exe", b"old-launcher")] { root.write(p, b); }
        let zip = TestZipBuilder::new().dir("Larp/").dir("Larp/bin/").file("Larp/bin/larp.exe", b"new-binary").file("Larp/bin/shader-replace/new.dxil", b"dxil-data").file("Larp/LarpLauncher.exe", b"new-launcher").finish();
        assert!(extract_update_zip(&zip, root.path(), true, |_| {}).is_err());
        assert_eq!(extract_update_zip(&zip, root.path(), false, |_| {}).unwrap(), InstallSummary { files_written: 3, files_skipped_protected: 0, self_updated: true });
        for (p, exp) in [("bin/larp.exe", &b"new-binary"[..]), ("bin/shader-replace/new.dxil", b"dxil-data"), ("bin/keep-extra.txt", b"keep-me"), ("LarpLauncher.exe.old", b"old-launcher"), ("LarpLauncher.exe", b"new-launcher")] { assert_eq!(root.read(p), exp); }
    }
    #[test] fn protected_user_files_are_never_overwritten() {
        let root = TempDir::new("protected");
        let protected: &[(&str, &[u8])] = &[("data/7952987A/settings.ini", b"user-settings"), ("cache/shaders.bin", b"user-cache"), ("options.ini", b"user-options"), ("controls.ini", b"user-controls"), ("game_dir.txt", b"C:\\MyGame"), ("game-dir.txt", b"C:\\MyGame"), ("launcher_prefs.ini", b"profile=series-s\n")];
        let mut z = TestZipBuilder::new();
        z.file("bin/larp.exe", b"new-larp");
        for &(rel, orig) in protected { root.write(rel, orig); z.file(rel, b"overwrite-attempt"); }
        assert_eq!(extract_update_zip(&z.finish(), root.path(), false, |_| {}).unwrap(), InstallSummary { files_written: 1, files_skipped_protected: 7, self_updated: false });
        assert_eq!(root.read("bin/larp.exe"), b"new-larp");
        for &(rel, orig) in protected { assert_eq!(root.read(rel), orig); }
    }
    #[test] fn parse_releases_json_and_recommend_assets() {
        let sample = r#"[{"tag_name":"v0.9.0-rc1","name":"LarpCity v0.9.0 RC1","published_at":"2026-12-01T10:00:00Z","prerelease":true,"draft":false,"body":"- Faster shader compile\n- AMD fixes","html_url":"https://github.com/larpcity/larp/releases/tag/v0.9.0-rc1","assets":[{"name":"larp-windows-nvidia-UPDATE.zip","browser_download_url":"https://github.com/larpcity/larp/releases/download/v0.9.0-rc1/larp-windows-nvidia-UPDATE.zip","size":12345678},{"name":"larp-windows-amd-UPDATE.zip","browser_download_url":"https://github.com/larpcity/larp/releases/download/v0.9.0-rc1/larp-windows-amd-UPDATE.zip","size":12345000},{"name":"larp-linux-proton-UPDATE.zip","browser_download_url":"https://github.com/larpcity/larp/releases/download/v0.9.0-rc1/larp-linux-proton-UPDATE.zip","size":11000000},{"name":"SHA256SUMS.txt","browser_download_url":"https://github.com/larpcity/larp/releases/download/v0.9.0-rc1/SHA256SUMS.txt","size":256},{"name":"spoofed-UPDATE.zip","browser_download_url":"https://evil.example.com/spoofed-UPDATE.zip","size":999}]}]"#;
        let releases = parse_releases_json(sample).unwrap();
        assert_eq!(releases.len(), 1);
        let rel = &releases[0];
        assert_eq!((rel.tag_name.as_str(), rel.published_at.as_str(), rel.assets.len()), ("v0.9.0-rc1", "2026-12-01T10:00:00Z", 3));
        assert!(rel.prerelease && rel.body.contains("Faster shader compile"));
        for (t, idx) in [(PlatformTarget::WindowsNvidia, 0), (PlatformTarget::WindowsAmd, 1), (PlatformTarget::LinuxProton, 2)] { assert_eq!(recommend_asset(&rel.assets, t), Some(idx)); }
    }
    #[test] fn release_marker_file_takes_precedence_over_log_fallback() {
        let root = TempDir::new("release-marker");
        let paths = LarpPaths::from_root(root.path().to_path_buf());
        assert_eq!(detect_installed_version(&paths), None);
        root.write("logs/play.log", b"LarpCity starting up (larp v0.8.0-beta)\n");
        assert_eq!(detect_installed_version(&paths).as_deref(), Some("v0.8.0-beta)"));
        save_installed_release_tag(&paths.root, "v0.9.1-rc2").unwrap();
        assert_eq!(detect_installed_version(&paths).as_deref(), Some("v0.9.1-rc2"));
    }
    #[test] fn gpu_vendor_parsing_and_unknown_target_returns_no_recommendation() {
        for &(input, expected) in &[
            ("Name : NVIDIA GeForce RTX 4090\r\nAdapterCompatibility : NVIDIA\r\n", Some(PlatformTarget::WindowsNvidia)),
            ("Name : AMD Radeon RX 7900 XTX\r\nAdapterCompatibility : Advanced Micro Devices, Inc.\r\n", Some(PlatformTarget::WindowsAmd)),
            ("Name : Intel(R) UHD Graphics 770\nAdapterCompatibility : Intel Corporation\n\nName : NVIDIA GeForce RTX 4070\nAdapterCompatibility : NVIDIA\n", Some(PlatformTarget::WindowsNvidia)),
            ("Name : AMD Radeon(TM) Graphics\nAdapterCompatibility : Advanced Micro Devices, Inc.\n\nName : NVIDIA GeForce RTX 4060 Laptop GPU\nAdapterCompatibility : NVIDIA\n", None),
            ("Name : Intel(R) Arc(TM) A770\nAdapterCompatibility : Intel Corporation", None),
            ("Name : Microsoft Basic Display Adapter\nAdapterCompatibility : (Standard display types)", None), ("", None),
        ] { assert_eq!(parse_gpu_vendor_output(input), expected); }
        let assets = ["larp-windows-nvidia-UPDATE.zip", "larp-windows-amd-UPDATE.zip"].map(|n| ReleaseAsset { name: n.into(), download_url: format!("https://github.com/larpcity/larp/releases/download/v1/{n}"), size: 100 });
        assert_eq!((PlatformTarget::Unknown.asset_hint(), recommend_asset(&assets, PlatformTarget::Unknown)), (None, None));
    }
    #[test] fn external_larp_running_or_locked_refuses_install_and_leaves_root_untouched() {
        for ok in ["larp.exe                     12345 Console                    1     50,000 K\r\n", "\"larp.exe\",\"12345\",\"Console\",\"1\",\"50,000 K\"\r\n"] { assert!(parse_tasklist_has_larp(ok)); }
        for no in ["INFO: No tasks are running which match the specified criteria.\r\n", "LarpLauncher.exe             4321 Console                    1     25,000 K\r\n", ""] { assert!(!parse_tasklist_has_larp(no)); }
        let root = TempDir::new("larp-locked");
        let larp_exe = root.write("bin/larp.exe", b"old-larp"); root.write("LarpLauncher.exe", b"old-launcher");
        let zip = TestZipBuilder::new().file("LarpLauncher.exe", b"new-launcher").file("bin/larp.exe", b"new-larp").file("bin/new_file.dll", b"new-dll").finish();
        let assert_untouched = || { assert_eq!((root.read("bin/larp.exe"), root.read("LarpLauncher.exe")), (b"old-larp".to_vec(), b"old-launcher".to_vec())); assert!(!root.path().join("LarpLauncher.exe.old").exists() && !root.path().join("bin/new_file.dll").exists()); };
        #[cfg(windows)] {
            let lock_handle = File::open(&larp_exe).unwrap();
            assert!(is_larp_exe_locked(root.path()));
            let err = extract_update_zip(&zip, root.path(), false, |_| {}).unwrap_err().to_string();
            assert!(err.contains("running") || err.contains("locked")); assert_untouched();
            drop(lock_handle); assert!(!is_larp_exe_locked(root.path()));
        }
        assert!(extract_update_zip(&zip, root.path(), true, |_| {}).unwrap_err().to_string().contains("running")); assert_untouched();
    }
    #[test] fn staged_zip_extraction_cleans_up_staging_and_aborts_cleanly_on_error() {
        let (sp, root_ok) = (TempDir::new("staging-parent"), TempDir::new("staging-ok"));
        let assert_empty = |msg: &str| assert_eq!(fs::read_dir(sp.path()).unwrap().count(), 0, "{msg}");
        root_ok.write("LarpLauncher.exe", b"old-launcher");
        let zip_ok = TestZipBuilder::new().file("LarpLauncher.exe", b"new-launcher").file("bin/larp.exe", b"new-larp").finish();
        assert_eq!(extract_update_zip_with_staging_parent(&zip_ok, root_ok.path(), sp.path(), false, |_| {}).unwrap(), InstallSummary { files_written: 2, files_skipped_protected: 0, self_updated: true });
        assert_eq!((root_ok.read("LarpLauncher.exe"), root_ok.read("LarpLauncher.exe.old"), root_ok.read("bin/larp.exe")), (b"new-launcher".to_vec(), b"old-launcher".to_vec(), b"new-larp".to_vec()));
        assert_empty("staging directory must be cleaned up on success");
        let check_abort = |tag: &str, zip: &[u8], extra: Option<&str>, msg: &str| {
            let root = TempDir::new(tag); root.write("LarpLauncher.exe", b"old-launcher");
            assert!(extract_update_zip_with_staging_parent(zip, root.path(), sp.path(), false, |_| {}).is_err());
            assert!(root.read("LarpLauncher.exe") == b"old-launcher" && !root.path().join("LarpLauncher.exe.old").exists() && !root.path().join("bin/good.dll").exists());
            if let Some(p) = extra { assert!(!root.path().join(p).exists()); }
            assert_empty(msg);
        };
        check_abort("staging-slip", &TestZipBuilder::new().file("LarpLauncher.exe", b"new-launcher").file("bin/good.dll", b"good-dll").file("../evil.exe", b"evil").finish(), None, "staging directory must be cleaned up on Zip-Slip error");
        check_abort("staging-corrupt", &TestZipBuilder::new().file("LarpLauncher.exe", b"new-launcher").file("bin/good.dll", b"good-dll").corrupt_deflate("bin/corrupt.dll").finish(), Some("bin/corrupt.dll"), "staging directory must be cleaned up on corrupt entry error");
    }
    #[test] fn zip_bomb_oversized_entry_is_rejected_before_allocation() {
        let root = TempDir::new("zip-bomb-entry");
        for bad_size in [MAX_ZIP_ENTRY_BYTES as u32 + 1, u32::MAX] {
            let zip = TestZipBuilder::new().add_raw("bin/bomb.bin", &[0x03, 0x00], bad_size, 8, 0o100_644 << 16).finish();
            assert!(extract_update_zip(&zip, root.path(), false, |_| {}).unwrap_err().to_string().contains("exceeding limit") && !root.path().join("bin/bomb.bin").exists());
        }
    }
    #[test] fn zip_bomb_total_uncompressed_size_exceeding_limit_is_rejected() {
        let (root, mut z) = (TempDir::new("zip-bomb-total"), TestZipBuilder::new());
        for i in 0..5 { z.add_raw(&format!("bin/part{i}.bin"), &[0x03, 0x00], 250 * 1024 * 1024, 8, 0o100_644 << 16); }
        assert!(extract_update_zip(&z.finish(), root.path(), false, |_| {}).unwrap_err().to_string().contains("total uncompressed size exceeds") && !root.path().join("bin/part0.bin").exists());
    }
    #[test] fn download_rejects_oversized_asset_and_oversized_response_stream() {
        let (tmp, big) = (TempDir::new("dl-cap"), ReleaseAsset { name: "larp-v9.9.9-windows-nvidia-UPDATE.zip".into(), download_url: "https://github.com".into(), size: MAX_DOWNLOAD_BYTES + 1 });
        assert!(download_asset_to_file(&big, &tmp.path().join("out.zip"), MAX_DOWNLOAD_BYTES, |_| {}).is_err());
        let mut out1 = File::create(tmp.path().join("hdr.zip")).unwrap();
        assert!(read_bounded_http_stream(&mut Cursor::new(&b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\nPK\x03\x04"[..]), 1024, Some("t.zip"), None, DownloadSink::File(&mut out1), &mut |_| {}).unwrap_err().to_string().contains("Content-Length"));
        let mut stream = b"HTTP/1.1 200 OK\r\n\r\n".to_vec(); stream.extend(std::iter::repeat_n(b'A', 4096));
        let mut out2 = File::create(tmp.path().join("st.zip")).unwrap();
        assert!(read_bounded_http_stream(&mut Cursor::new(&stream), 1024, Some("t.zip"), None, DownloadSink::File(&mut out2), &mut |_| {}).unwrap_err().to_string().contains("maximum allowed size"));
    }
    #[test] fn transactional_commit_rolls_back_all_changes_on_mid_install_failure() {
        let (root, stage) = (TempDir::new("tx-rb"), TempDir::new("tx-st"));
        root.write("bin/larp.exe", b"orig-larp"); root.write("bin/extra.dll", b"orig-dll");
        let (files_root, backup_root) = (stage.path().join("files"), stage.path().join("rollback"));
        fs::create_dir_all(files_root.join("bin/shader-replace")).unwrap();
        for (p, b) in [("bin/larp.exe", &b"new-larp"[..]), ("bin/shader-replace/new.dxil", b"new-dxil"), ("bin/extra.dll", b"new-dll")] { fs::write(files_root.join(p), b).unwrap(); }
        let (staged, mut n) = (vec![PathBuf::from("bin/larp.exe"), PathBuf::from("bin/shader-replace/new.dxil"), PathBuf::from("bin/extra.dll")], 0usize);
        let res = commit_staged_files_with(&files_root, &backup_root, root.path(), &[PathBuf::from("bin/shader-replace")], &staged, 0, staged.len(), |_, s, d| { n += 1; if n == 3 { bail!("injected error"); } fs::copy(s, d)?; Ok(()) }, &mut |_| {});
        assert!(res.is_err() && root.read("bin/larp.exe") == b"orig-larp" && root.read("bin/extra.dll") == b"orig-dll" && !root.path().join("bin/shader-replace/new.dxil").exists());
    }
    #[test] fn transactional_commit_restores_launcher_exe_when_self_update_copy_fails() {
        let (root, stage) = (TempDir::new("tx-su"), TempDir::new("tx-su-st"));
        root.write("bin/larp.exe", b"orig-larp"); root.write("LarpLauncher.exe", b"orig-launcher");
        let (files_root, backup_root) = (stage.path().join("files"), stage.path().join("rollback"));
        fs::create_dir_all(files_root.join("bin")).unwrap();
        fs::write(files_root.join("bin/larp.exe"), b"new-larp").unwrap(); fs::write(files_root.join("LarpLauncher.exe"), b"new-launcher").unwrap();
        let staged = vec![PathBuf::from("bin/larp.exe"), PathBuf::from("LarpLauncher.exe")];
        let res = commit_staged_files_with(&files_root, &backup_root, root.path(), &[], &staged, 0, staged.len(), |rel, s, d| { if is_launcher_exe_path(rel) { bail!("injected self-update error"); } fs::copy(s, d)?; Ok(()) }, &mut |_| {});
        assert!(res.is_err() && root.read("bin/larp.exe") == b"orig-larp" && root.read("LarpLauncher.exe") == b"orig-launcher" && !root.path().join("LarpLauncher.exe.old").exists());
    }
    #[test] fn asset_filter_matches_os_and_gpu_combinations() {
        let (win_nv, win_nv_e, win_amd, win_intel) = ("larp-v1.2.6-rc.1-windows-UPDATE.zip", "larp-v1.2.6-rc.1-windows-nvidia-UPDATE.zip", "larp-v1.2.6-rc.1-windows-amd-UPDATE.zip", "larp-v1.2.6-rc.1-windows-intel-UPDATE.zip");
        let (lin_nv, lin_amd, lin_intel) = ("larp-v1.2.6-rc.1-linux-nvidia-UPDATE.zip", "larp-v1.2.6-rc.1-linux-amd-UPDATE.zip", "larp-v1.2.6-rc.1-linux-intel-UPDATE.zip");
        for (name, os, gpu, exp) in [
            (win_nv, OsFilter::Windows, GpuFilter::Nvidia, true), (win_nv, OsFilter::Windows, GpuFilter::Amd, false), (win_nv, OsFilter::Windows, GpuFilter::Intel, false),
            (win_nv, OsFilter::Linux, GpuFilter::Nvidia, false), (win_nv_e, OsFilter::Windows, GpuFilter::Nvidia, true), (win_amd, OsFilter::Windows, GpuFilter::Amd, true),
            (win_amd, OsFilter::Windows, GpuFilter::Nvidia, false), (win_intel, OsFilter::Windows, GpuFilter::Intel, true), (win_intel, OsFilter::Windows, GpuFilter::Nvidia, false),
            (lin_nv, OsFilter::Linux, GpuFilter::Nvidia, true), (lin_nv, OsFilter::Windows, GpuFilter::Nvidia, false), (lin_amd, OsFilter::Linux, GpuFilter::Amd, true),
            (lin_amd, OsFilter::Linux, GpuFilter::Nvidia, false), (lin_intel, OsFilter::Linux, GpuFilter::Intel, true), (lin_intel, OsFilter::All, GpuFilter::All, true),
        ] { assert_eq!(asset_matches_filters(name, os, gpu), exp, "{name} ({os:?}, {gpu:?})"); }
        let assets = [win_amd, win_nv, lin_amd].map(|n| ReleaseAsset { name: n.into(), download_url: format!("https://github.com/larpcity/larp/releases/download/v1.2.6-rc.1/{n}"), size: 100 });
        assert_eq!((recommend_asset(&assets, PlatformTarget::WindowsNvidia), recommend_asset(&assets, PlatformTarget::WindowsAmd), recommend_asset(&assets, PlatformTarget::LinuxProton)), (Some(1), Some(0), Some(2)));
    }
    #[test] fn rejects_exact_duplicate_zip_paths_and_preserves_original_file() {
        let root = TempDir::new("dup-exact"); root.write("bin/larp.exe", b"orig-binary");
        let zip = TestZipBuilder::new().file("bin/larp.exe", b"first").file("bin/larp.exe", b"second").finish();
        assert!(parse_zip_entries(&mut Cursor::new(&zip)).err().expect("expected duplicate error").to_string().contains("duplicate"));
        assert!(extract_update_zip(&zip, root.path(), false, |_| {}).is_err() && root.read("bin/larp.exe") == b"orig-binary");
    }
    #[test] fn rejects_case_only_duplicate_zip_paths_and_preserves_original_file() {
        let root = TempDir::new("dup-case"); root.write("bin/larp.exe", b"orig-binary");
        let zip = TestZipBuilder::new().file("bin/larp.exe", b"first").file("BIN/LARP.EXE", b"second").finish();
        assert!(parse_zip_entries(&mut Cursor::new(&zip)).err().expect("expected case duplicate error").to_string().contains("duplicate"));
        assert!(extract_update_zip(&zip, root.path(), false, |_| {}).is_err() && root.read("bin/larp.exe") == b"orig-binary");
    }
    #[test] fn rejects_file_directory_collision_in_zip_archive() {
        for zip in [TestZipBuilder::new().file("bin/x", b"file").file("bin/x/y", b"nested").finish(), TestZipBuilder::new().dir("bin/x/").file("bin/x", b"file").finish(), TestZipBuilder::new().file("bin/x", b"file").dir("BIN/X/").finish()] {
            assert!(parse_zip_entries(&mut Cursor::new(&zip)).err().expect("expected collision error").to_string().contains("collision"));
        }
    }
    #[test] fn streaming_file_backed_extraction_handles_stored_and_deflate_entries() {
        let payload = b"LarpCity streaming deflate test payload! ".repeat(2000);
        let mut comp_buf = vec![0u8; zlib_rs::compress_bound(payload.len()) + 64];
        let (compressed, rc) = zlib_rs::compress_slice(&mut comp_buf, &payload, zlib_rs::DeflateConfig { window_bits: -15, ..Default::default() });
        assert_eq!(rc, zlib_rs::ReturnCode::Ok);
        let zip_bytes = TestZipBuilder::new().file("bin/stored.txt", b"hello-stored").add_raw("bin/deflated.bin", compressed, payload.len() as u32, 8, 0o100_644 << 16).finish();
        let work = TempDir::new("stream-file");
        let mut file = File::open(work.write("archive.zip", &zip_bytes)).unwrap();
        let (archive_len, entries) = (file.seek(SeekFrom::End(0)).unwrap(), parse_zip_entries(&mut file).unwrap());
        assert_eq!(entries.len(), 2);
        let (out_stored, out_deflated) = (work.path().join("out_stored.txt"), work.path().join("out_deflated.bin"));
        extract_zip_entry_to_file(&mut file, archive_len, &entries[0], &out_stored).unwrap();
        extract_zip_entry_to_file(&mut file, archive_len, &entries[1], &out_deflated).unwrap();
        assert_eq!((fs::read(&out_stored).unwrap(), fs::read(&out_deflated).unwrap()), (b"hello-stored".to_vec(), payload));
    }
}
