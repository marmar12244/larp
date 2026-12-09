//! Windowless game launcher, live log tailing, error diagnostics, native folder picker, and silent CLI runner.

use std::{
    collections::VecDeque, fs::{self, File}, io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf}, process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, Ordering}}, thread, time::{Duration, Instant},
};
use anyhow::{Context, Result, anyhow, bail};
use crate::paths::{LarpPaths, decode_text};
#[cfg(windows)] use std::os::windows::process::CommandExt;
#[cfg(windows)] pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn format_elapsed(secs: impl Into<f64>) -> String {
    let total = secs.into().max(0.0).floor() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}h {m}m") } else if m > 0 { format!("{m}m {s}s") } else { format!("{s}s") }
}
fn format_thousands(n: u64) -> String {
    let (s, mut out) = (n.to_string(), String::new());
    for (i, ch) in s.chars().enumerate() { if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(','); } out.push(ch); }
    out
}
fn parse_host_telemetry(line: &str) -> Option<(LaunchPhase, String)> {
    let clean = strip_ansi_codes(line);
    let (_, body) = clean.split_once("larp_gpu::host:")?;
    let (before_fps, after_fps) = body.split_once(" fps")?;
    let fps = before_fps.split_whitespace().last()?;
    let ms = after_fps.split_once(" ms/frame").and_then(|(b, _)| b.split(|c: char| c == ',' || c.is_whitespace()).rfind(|t| !t.is_empty()));
    let gpu = body.split_once("the card about ").and_then(|(_, r)| r.split_once("% busy")).map(|(g, _)| g.trim());
    let pending: u64 = body.split_once(" being made)").and_then(|(b, _)| b.rsplit_once('(')).and_then(|(_, n)| n.trim().parse().ok()).unwrap_or(0);
    let mut status = format!("{fps} fps");
    if let Some(m) = ms { status.push_str(&format!(" · {m} ms")); }
    if let Some(g) = gpu { status.push_str(&format!(" · GPU {g}%")); }
    if pending > 0 { let fmt_n = format_thousands(pending); status.push_str(&format!(" · {fmt_n} pipelines building")); Some((LaunchPhase::CompilingShaders(format!("{fmt_n} pipelines")), status)) }
    else { Some((LaunchPhase::Running, status)) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ConsoleProfile { SeriesS, SeriesX }
impl ConsoleProfile {
    pub fn as_arg(self) -> &'static str { match self { Self::SeriesS => "series-s", Self::SeriesX => "series-x" } }
    pub fn label(self) -> &'static str { match self { Self::SeriesS => "Xbox Series S", Self::SeriesX => "Xbox Series X" } }
}
#[derive(Clone, Debug)] pub struct LaunchError { pub exit_code: i32, pub hex_code: String, pub error_lines: Vec<String>, pub hint: Option<String>, pub err_log_path: PathBuf }
#[derive(Clone, Debug, PartialEq, Eq)] pub enum LaunchPhase { Idle, Launching, LoadingImage, CompilingShaders(String), Running, FinishedOk, Failed }
#[derive(Clone, Debug)] pub struct LaunchSnapshot { pub phase: LaunchPhase, pub running: bool, pub elapsed_secs: f32, pub status_line: String, pub recent_lines: Vec<String>, pub last_error: Option<LaunchError> }

struct LaunchState { phase: LaunchPhase, running: bool, child_pid: Option<u32>, stop_requested: bool, started_at: Option<Instant>, finished_elapsed: f32, status_line: String, recent_lines: VecDeque<String>, last_error: Option<LaunchError> }
impl LaunchState {
    fn new() -> Self { Self { phase: LaunchPhase::Idle, running: false, child_pid: None, stop_requested: false, started_at: None, finished_elapsed: 0.0, status_line: "Ready to launch".to_owned(), recent_lines: VecDeque::with_capacity(64), last_error: None } }
    fn push_line(&mut self, line: String) {
        let trimmed = line.trim();
        if trimmed.is_empty() { return; }
        if let Some((phase, status)) = parse_host_telemetry(trimmed) { self.phase = phase; self.status_line = status; }
        else {
            if let Some(next) = classify_phase_line(trimmed, &self.phase) { self.phase = next; }
            if !self.status_line.contains(" fps") {
                self.status_line = if trimmed.to_ascii_lowercase().contains("first settings apply") { "Game running".to_owned() } else { trimmed.to_owned() };
            }
        }
        if self.recent_lines.len() >= 60 { self.recent_lines.pop_front(); }
        self.recent_lines.push_back(trimmed.to_owned());
    }
}

pub fn parse_tasklist_csv_pid(output: &str) -> Option<u32> {
    for line in output.lines().map(str::trim) {
        let mut parts = line.split("\",\"");
        let (Some(name), Some(pid_str)) = (parts.next().map(|s| s.trim_start_matches('"')), parts.next().map(|s| s.trim_end_matches('"'))) else { continue; };
        if name.eq_ignore_ascii_case("larp.exe") && let Ok(pid) = pid_str.parse::<u32>() { return Some(pid); }
    }
    None
}
fn find_running_larp_pid() -> Option<u32> {
    #[cfg(windows)] { parse_tasklist_csv_pid(&decode_text(&Command::new("tasklist").args(["/FI", "IMAGENAME eq larp.exe", "/FO", "CSV", "/NH"]).creation_flags(CREATE_NO_WINDOW).output().ok()?.stdout)) }
    #[cfg(not(windows))] { decode_text(&Command::new("pgrep").args(["-x", "larp"]).output().ok()?.stdout).lines().next()?.trim().parse::<u32>().ok() }
}
fn estimate_external_start(play_log: &Path) -> Instant {
    let age = fs::metadata(play_log).ok().and_then(|m| m.created().or_else(|_| m.modified()).ok()).and_then(|t| t.elapsed().ok()).unwrap_or_default();
    Instant::now().checked_sub(age).unwrap_or_else(Instant::now)
}

pub struct LaunchController { state: Arc<Mutex<LaunchState>>, watcher_started: AtomicBool }
impl Default for LaunchController { fn default() -> Self { Self::new() } }
#[derive(Clone, Debug, PartialEq, Eq)] struct LaunchCommandPlan { program: PathBuf, args: Vec<String>, env: Vec<(&'static str, String)>, working_dir: PathBuf, direct_log_capture: bool }

fn build_launch_plan(paths: &LarpPaths, profile: ConsoleProfile, skip_intro: bool, frame_rate: Option<u32>, stream_budget: Option<u32>) -> Result<LaunchCommandPlan> {
    if paths.launch_ps1.is_file() {
        let mut args: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"].into_iter().map(str::to_owned).collect();
        args.push(paths.launch_ps1.to_string_lossy().into_owned());
        if profile == ConsoleProfile::SeriesS { args.push("-SeriesS".to_owned()); }
        if !skip_intro { args.push("-Intro".to_owned()); }
        return Ok(LaunchCommandPlan { program: PathBuf::from("powershell.exe"), args, env: Vec::new(), working_dir: paths.root.clone(), direct_log_capture: false });
    }
    if !paths.larp_exe.is_file() { bail!("Neither {} nor {} exists. Place LarpLauncher.exe in your Larp\\ root folder.", paths.launch_ps1.display(), paths.larp_exe.display()); }
    let game_dir = paths.read_game_dir().ok_or_else(|| anyhow!("Game folder is not configured ({} is missing or empty).", paths.game_dir_txt.display()))?;
    let game_exe = game_dir.join("game_scarlett_master.exe");
    if !game_exe.is_file() { bail!("game_scarlett_master.exe was not found in {}", game_dir.display()); }
    let mut args = vec!["run".into(), game_exe.to_string_lossy().into_owned(), "--execute".into(), "--console".into(), profile.as_arg().into()];
    if let Some(mb) = stream_budget { args.extend(["--stream-budget".into(), mb.to_string()]); }
    if skip_intro { args.extend(["--".into(), "-skipToIIS".into()]); }
    let mut env = vec![("LARP_CACHE_DIR", paths.cache_dir.to_string_lossy().into_owned()), ("LARP_DATA_DIR", paths.data_dir.to_string_lossy().into_owned())];
    if skip_intro { env.push(("LARP_SKIP_INTRO", "1".into())); }
    for (sub, var) in [("dlss", "LARP_DLSS_PATH"), ("fsr", "LARP_FSR_PATH"), ("shader-replace", "LARP_SHADER_REPLACE")] {
        let dir = paths.bin_dir.join(sub);
        if dir.is_dir() { env.push((var, dir.to_string_lossy().into_owned())); }
    }
    let controls_ini = paths.root.join("controls.ini");
    if controls_ini.is_file() { env.push(("LARP_CONTROLS_INI", controls_ini.to_string_lossy().into_owned())); }
    if let Some(fps) = frame_rate { env.push(("LARP_FRAME_RATE", fps.to_string())); }
    Ok(LaunchCommandPlan { program: paths.larp_exe.clone(), args, env, working_dir: paths.root.clone(), direct_log_capture: true })
}
fn classify_phase_line(line: &str, current: &LaunchPhase) -> Option<LaunchPhase> {
    let lc = line.to_ascii_lowercase();
    if ["every queued one is made", "first settings apply", "swapchain", "created window", "title gets its input", "first frame presented"].iter().any(|p| lc.contains(p)) { return Some(LaunchPhase::Running); }
    if ["pipelines:", "compiling", "prewarming"].iter().any(|p| lc.contains(p)) { return (*current != LaunchPhase::Running).then(|| LaunchPhase::CompilingShaders(line.to_owned())); }
    if matches!(current, LaunchPhase::Idle | LaunchPhase::Launching) && ["loading", "mapping", "d3d12", "host device", "game_scarlett_master"].iter().any(|p| lc.contains(p)) { return Some(LaunchPhase::LoadingImage); }
    None
}
pub(crate) fn diagnostic_hint(exit_code: i32, error_lines: &[String]) -> Option<String> {
    let joined = error_lines.join("\n").to_ascii_lowercase();
    if joined.contains("no replacement shaders") { return Some("Missing bin\\shader-replace\\ folder. Place LarpLauncher.exe inside the full Larp\\ runtime package next to bin\\shader-replace\\.".into()); }
    if joined.contains("game-dir.txt") || joined.contains("game_scarlett_master.exe") { return Some("Game folder is not configured or missing game_scarlett_master.exe. Use Browse Folder to select your unpacked game dump.".into()); }
    if joined.contains("options.ini") && joined.contains("not an option") { return Some("options.ini contains an unsupported key or value. Reset Engine & Streaming settings to safe defaults and try again.".into()); }
    Some(match exit_code {
        -2005270523 => "DXGI_ERROR_DEVICE_REMOVED (0x887A0005): On NVIDIA GPUs, set the driver shader heap to 2048 MB (or 1024 MB on 8-10 GB cards) via Admin PowerShell: `bin\\larp.exe nv-profile --mb 2048`. On 8-12 GB cards, also use Series S and set stream_budget = 2500.",
        -2005270522 => "DXGI_ERROR_DEVICE_HUNG (0x887A0006): GPU driver reset or hang. Try Series S, lower stream_budget in Engine & Streaming, check NVIDIA shader heap (nv-profile), or rebuild the shader cache.",
        -1073740791 => "Intentional abort (0xC0000409, often WaterTarget: no host copy): Force bin\\larp.exe to High Performance GPU in Windows Graphics Settings (fixes laptops/iGPUs), use Series S, set stream_budget = 2000-2500, and ensure your Windows SSD pagefile is enabled.",
        -1073741819 => "Access violation (0xC0000005): On AMD Radeon GPUs (amdxc64.dll during shader compilation), update to the latest AMD build and run Rebuild All Shaders. Otherwise inspect data\\7952987A\\crashes.log.",
        -2147483645 => "Engine assertion / breakpoint (0x80000003): Check data\\7952987A\\crashes.log for the +0x offset (+0x3e42541 = missing data\\ttdb\\graphics\\ttdb_graphics.ttpf; +0x2219650 = Series S with upscaler_mode=native; +0x247af2d = unsupported resolution).",
        78 => "Unsupported GPU (exit 78): Host GPU lacks DirectX Ray Tracing (DXR tier 0.0). A DXR-capable GPU is required.",
        _ => return None,
    }.to_owned())
}
pub(crate) fn strip_ansi_codes(s: &str) -> String {
    let (mut out, mut chars) = (String::with_capacity(s.len()), s.chars().peekable());
    while let Some(ch) = chars.next() {
        if ch == '\x1b' { if chars.peek() == Some(&'[') { let _ = chars.next(); for c in chars.by_ref() { if c.is_ascii_alphabetic() { break; } } } } else { out.push(ch); }
    }
    out
}
fn collect_error_lines(err_log_path: &Path, play_log_path: &Path, captured_stderr: &[String]) -> Vec<String> {
    const MAX: usize = 40;
    const KW: &[&str] = &["error", "panic", "fatal", "stopping", "failed", "unsupported gpu", "device removed", "exception"];
    let clean_tail = |iter: Vec<&str>| { let ls: Vec<String> = iter.into_iter().map(str::trim_end).filter(|l| !l.trim().is_empty()).map(strip_ansi_codes).collect(); (!ls.is_empty()).then(|| ls[ls.len().saturating_sub(MAX)..].to_vec()) };
    if let Ok(bytes) = fs::read(err_log_path) && let Some(lines) = clean_tail(decode_text(&bytes).lines().collect()) { return lines; }
    if let Some(lines) = clean_tail(captured_stderr.iter().map(String::as_str).collect()) { return lines; }
    let tail = read_log_tail(play_log_path, MAX);
    let highlighted: Vec<String> = tail.lines().filter(|l| { let lc = l.to_ascii_lowercase(); KW.iter().any(|k| lc.contains(k)) }).map(strip_ansi_codes).collect();
    if !highlighted.is_empty() { return highlighted; }
    let all: Vec<&str> = tail.lines().collect();
    all[all.len().saturating_sub(15)..].iter().map(|l| strip_ansi_codes(l)).collect()
}
fn poll_log_file(path: &Path, offset: &mut u64, partial: &mut String, out: &mut Vec<String>) {
    let (Ok(mut file), Ok(len)) = (File::open(path), fs::metadata(path).map(|m| m.len())) else { return; };
    if len < *offset { *offset = 0; partial.clear(); }
    if len == *offset || file.seek(SeekFrom::Start(*offset)).is_err() { return; }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() { return; }
    *offset += buf.len() as u64;
    partial.push_str(&String::from_utf8_lossy(&buf));
    while let Some(nl) = partial.find('\n') { let line = partial[..nl].trim_end_matches('\r').to_owned(); partial.drain(..=nl); if !line.trim().is_empty() { out.push(line); } }
}
fn spawn_pipe_reader<R: Read + Send + 'static>(name: &str, pipe: R, state: Arc<Mutex<LaunchState>>, mut log_file: Option<File>, err_buf: Option<Arc<Mutex<Vec<String>>>>) -> Option<thread::JoinHandle<()>> {
    thread::Builder::new().name(name.into()).spawn(move || {
        let (mut reader, mut raw) = (BufReader::new(pipe), Vec::new());
        while reader.read_until(b'\n', &mut raw).unwrap_or(0) > 0 {
            if let Some(ref mut f) = log_file { let _ = f.write_all(&raw); }
            let line = String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']).to_owned();
            raw.clear();
            if !line.trim().is_empty() { if let Some(ref eb) = err_buf { lock(eb).push(line.clone()); } lock(&state).push_line(line); }
        }
    }).ok()
}
fn drain_log_lines(path: &Path, offset: &mut u64, partial: &mut String, state: &Arc<Mutex<LaunchState>>, flush: bool) {
    let mut lines = Vec::new();
    poll_log_file(path, offset, partial, &mut lines);
    if flush && !partial.trim().is_empty() { lines.push(std::mem::take(partial)); }
    if !lines.is_empty() { let mut g = lock(state); for line in lines { g.push_line(line); } }
}

impl LaunchController {
    pub fn new() -> Self { Self { state: Arc::new(Mutex::new(LaunchState::new())), watcher_started: AtomicBool::new(false) } }
    pub fn start_external_watcher(&self, paths: LarpPaths) {
        if self.watcher_started.swap(true, Ordering::AcqRel) { return; }
        let state = Arc::clone(&self.state);
        let _ = thread::Builder::new().name("larp-ext-watcher".into()).spawn(move || {
            let (play_log, err_log) = (paths.logs_dir.join("play.log"), paths.logs_dir.join("play.log.err"));
            loop {
                if !lock(&state).running && let Some(pid) = find_running_larp_pid() {
                    let attached = {
                        let mut g = lock(&state);
                        if g.running { false } else {
                            g.running = true; g.phase = LaunchPhase::Running; g.child_pid = Some(pid); g.stop_requested = false;
                            g.started_at = Some(estimate_external_start(&play_log)); g.finished_elapsed = 0.0; g.status_line = "Game running".to_owned(); g.last_error = None;
                            for l in read_log_tail(&err_log, 10).lines() { g.push_line(l.to_owned()); }
                            true
                        }
                    };
                    if attached {
                        let (mut log_off, mut err_off, mut partial, mut err_partial) = (fs::metadata(&play_log).map_or(0, |m| m.len()), fs::metadata(&err_log).map_or(0, |m| m.len()), String::new(), String::new());
                        loop {
                            drain_log_lines(&play_log, &mut log_off, &mut partial, &state, false);
                            drain_log_lines(&err_log, &mut err_off, &mut err_partial, &state, false);
                            if find_running_larp_pid().is_none() || lock(&state).child_pid != Some(pid) { break; }
                            thread::sleep(Duration::from_millis(500));
                        }
                        drain_log_lines(&play_log, &mut log_off, &mut partial, &state, true);
                        drain_log_lines(&err_log, &mut err_off, &mut err_partial, &state, true);
                        let mut g = lock(&state);
                        if g.child_pid == Some(pid) {
                            g.finished_elapsed = g.started_at.map_or(0.0, |t| t.elapsed().as_secs_f32()); g.running = false; g.child_pid = None;
                            if g.stop_requested { g.stop_requested = false; g.phase = LaunchPhase::Idle; g.status_line = "Stopped by user.".into(); }
                            else { g.phase = LaunchPhase::FinishedOk; g.status_line = "Session exited cleanly.".into(); }
                        }
                    }
                }
                thread::sleep(Duration::from_secs(3));
            }
        });
    }
    pub fn snapshot(&self) -> LaunchSnapshot {
        let g = lock(&self.state);
        LaunchSnapshot { phase: g.phase.clone(), running: g.running, elapsed_secs: if g.running { g.started_at.map_or(0.0, |t| t.elapsed().as_secs_f32()) } else { g.finished_elapsed }, status_line: g.status_line.clone(), recent_lines: g.recent_lines.iter().cloned().collect(), last_error: g.last_error.clone() }
    }
    pub fn clear_error(&self) { let mut g = lock(&self.state); g.last_error = None; if g.phase == LaunchPhase::Failed { g.phase = LaunchPhase::Idle; g.status_line = "Ready to launch".to_owned(); } }
    pub fn stop(&self) {
        let pid = { let mut g = lock(&self.state); if !g.running { return; } g.stop_requested = true; g.status_line = "Stopping game process...".to_owned(); g.child_pid };
        if let Some(pid) = pid {
            #[cfg(windows)] { let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).creation_flags(CREATE_NO_WINDOW).status(); }
            #[cfg(not(windows))] { let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status(); }
        }
    }
    pub fn stop_and_wait(&self, timeout: Duration) -> bool {
        self.stop();
        let deadline = Instant::now() + timeout;
        loop { if !lock(&self.state).running { return true; } else if Instant::now() >= deadline { return false; } thread::sleep(Duration::from_millis(50)); }
    }
    pub fn start(&self, paths: &LarpPaths, profile: ConsoleProfile, skip_intro: bool, frame_rate: Option<u32>, stream_budget: Option<u32>) -> Result<()> {
        if lock(&self.state).running { bail!("A LarpCity session is already running."); }
        let plan = build_launch_plan(paths, profile, skip_intro, frame_rate, stream_budget)?;
        let _ = fs::create_dir_all(&paths.logs_dir);
        if plan.direct_log_capture { let _ = fs::create_dir_all(&paths.cache_dir); let _ = fs::create_dir_all(&paths.data_dir); }
        let (play_log_path, err_log_path) = (paths.logs_dir.join("play.log"), paths.logs_dir.join("play.log.err"));
        let (init_log_off, init_err_off) = if plan.direct_log_capture { (0, 0) } else { (fs::metadata(&play_log_path).map_or(0, |m| m.len()), fs::metadata(&err_log_path).map_or(0, |m| m.len())) };
        let mut cmd = Command::new(&plan.program);
        cmd.args(&plan.args).current_dir(&plan.working_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if !skip_intro { cmd.env_remove("LARP_SKIP_INTRO"); }
        for (k, v) in &plan.env { cmd.env(k, v); }
        #[cfg(windows)] cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().with_context(|| format!("failed to start launcher process {}", plan.program.display()))?;
        let started_at = Instant::now();
        {
            let mut g = lock(&self.state);
            g.phase = LaunchPhase::Launching; g.running = true; g.child_pid = Some(child.id()); g.stop_requested = false;
            g.started_at = Some(started_at); g.finished_elapsed = 0.0; g.status_line = format!("Launching {}...", profile.label()); g.recent_lines.clear(); g.last_error = None;
        }
        let (stdout, stderr, state, direct) = (child.stdout.take(), child.stderr.take(), Arc::clone(&self.state), plan.direct_log_capture);
        thread::Builder::new().name("larp-launch-monitor".into()).spawn(move || {
            let captured_stderr: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let stdout_h = stdout.and_then(|p| spawn_pipe_reader("larp-stdout", p, Arc::clone(&state), direct.then(|| File::create(&play_log_path).ok()).flatten(), None));
            let stderr_h = stderr.and_then(|p| spawn_pipe_reader("larp-stderr", p, Arc::clone(&state), direct.then(|| File::create(&err_log_path).ok()).flatten(), Some(Arc::clone(&captured_stderr))));
            let (mut log_off, mut partial, mut err_off, mut err_partial) = (init_log_off, String::new(), init_err_off, String::new());
            let exit_status = loop {
                if !direct { drain_log_lines(&play_log_path, &mut log_off, &mut partial, &state, false); drain_log_lines(&err_log_path, &mut err_off, &mut err_partial, &state, false); }
                match child.try_wait() { Ok(Some(s)) => break Ok(s), Ok(None) => thread::sleep(Duration::from_millis(120)), Err(e) => break Err(e) }
            };
            if let Some(h) = stdout_h { let _ = h.join(); }
            if let Some(h) = stderr_h { let _ = h.join(); }
            if !direct { drain_log_lines(&play_log_path, &mut log_off, &mut partial, &state, true); drain_log_lines(&err_log_path, &mut err_off, &mut err_partial, &state, true); }
            let mut g = lock(&state);
            g.running = false; g.child_pid = None; g.finished_elapsed = started_at.elapsed().as_secs_f32();
            match exit_status {
                Ok(s) if s.success() => { g.phase = LaunchPhase::FinishedOk; g.status_line = "Session exited cleanly.".into(); }
                Ok(_) if g.stop_requested => { g.stop_requested = false; g.phase = LaunchPhase::Idle; g.status_line = "Stopped by user.".into(); }
                Ok(s) => {
                    drop(g);
                    let code = s.code().unwrap_or(-1);
                    let (hex_code, error_lines) = (format!("0x{:08X}", code as u32), collect_error_lines(&err_log_path, &play_log_path, &lock(&captured_stderr).clone()));
                    let hint = diagnostic_hint(code, &error_lines);
                    let mut g = lock(&state);
                    g.phase = LaunchPhase::Failed; g.status_line = format!("Exited with code {code} ({hex_code})");
                    g.last_error = Some(LaunchError { exit_code: code, hex_code, error_lines, hint, err_log_path });
                }
                Err(e) => {
                    g.phase = LaunchPhase::Failed; g.status_line = format!("Failed to monitor process: {e}");
                    g.last_error = Some(LaunchError { exit_code: -1, hex_code: "0xFFFFFFFF".into(), error_lines: vec![e.to_string()], hint: None, err_log_path });
                }
            }
        }).context("failed to spawn launch monitor thread")?;
        Ok(())
    }
}

pub fn read_log_tail(path: &Path, max_lines: usize) -> String {
    const MAX_TAIL_BYTES: u64 = 256 * 1024;
    if max_lines == 0 { return String::new(); }
    let (Ok(mut file), Ok(len)) = (File::open(path), fs::metadata(path).map(|m| m.len())) else { return String::new(); };
    let truncated = len > MAX_TAIL_BYTES;
    if truncated && file.seek(SeekFrom::Start(len - MAX_TAIL_BYTES)).is_err() { return String::new(); }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() { return String::new(); }
    let text = decode_text(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if truncated && lines.len() > 1 { lines.remove(0); }
    strip_ansi_codes(&lines[lines.len().saturating_sub(max_lines)..].join("\n"))
}

#[cfg(windows)]
pub fn open_in_explorer(dir: &Path) -> Result<()> {
    let target = if dir.exists() { dir.to_path_buf() } else if let Some(p) = dir.parent().filter(|p| p.exists()) { p.to_path_buf() }
        else { fs::create_dir_all(dir).with_context(|| format!("failed to create folder {}", dir.display()))?; dir.to_path_buf() };
    Command::new("explorer.exe").arg(&target).spawn().with_context(|| format!("failed to open Explorer at {}", target.display()))?;
    Ok(())
}
#[cfg(not(windows))] pub fn open_in_explorer(_dir: &Path) -> Result<()> { bail!("File Explorer is only available on Windows") }

#[cfg(windows)]
pub fn pick_game_folder(initial: Option<&Path>) -> Result<Option<PathBuf>> {
    let start = initial.map(Path::to_path_buf);
    thread::Builder::new().name("larp-folder-picker".into()).spawn(move || pick_folder_com(start.as_deref()))
        .context("failed to spawn folder picker thread")?.join().map_err(|_| anyhow!("folder picker dialog panicked"))?
}
#[cfg(windows)]
fn pick_folder_com(initial: Option<&Path>) -> Result<Option<PathBuf>> {
    use std::{ffi::OsString, os::windows::ffi::{OsStrExt, OsStringExt}};
    use windows::{
        Win32::{System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            UI::Shell::{FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH}},
        core::{HRESULT, PCWSTR, w},
    };
    // SAFETY: Dedicated STA helper thread; all COM interfaces drop before `CoUninitialize`.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init.is_err() { bail!("COM initialization failed ({init:?})"); }
        let result = (|| -> windows::core::Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR)?;
            dialog.SetTitle(w!("Select Folder"))?;
            if let Some(dir) = initial.filter(|d| d.is_dir()) {
                let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None) { let _ = dialog.SetFolder(&item); }
            }
            if let Err(e) = dialog.Show(None) { return if e.code() == HRESULT::from_win32(1223) { Ok(None) } else { Err(e) }; }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
            Ok(Some(path))
        })();
        CoUninitialize();
        result.map_err(|e| anyhow!("folder picker failed: {e}"))
    }
}
#[cfg(not(windows))] pub fn pick_game_folder(_initial: Option<&Path>) -> Result<Option<PathBuf>> { bail!("native folder picker is only available on Windows") }

pub fn run_larp_tool_silent(larp_exe: &Path, root: &Path, args: &[&str]) -> Result<String> {
    if !larp_exe.is_file() { bail!("larp.exe not found at {}", larp_exe.display()); }
    let mut cmd = Command::new(larp_exe);
    cmd.args(args).current_dir(root).env("LARP_CACHE_DIR", root.join("cache")).env("LARP_DATA_DIR", root.join("data")).stdin(Stdio::null());
    #[cfg(windows)] cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().with_context(|| format!("failed to run {}", larp_exe.display()))?;
    let (stdout, stderr) = (decode_text(&output.stdout), decode_text(&output.stderr));
    let combined = [stdout.trim_end(), stderr.trim_end()].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n");
    if output.status.success() { Ok(combined) } else {
        let code = output.status.code().unwrap_or(-1);
        if combined.is_empty() { bail!("larp.exe exited with code {code}"); }
        bail!("larp.exe exited with code {code}:\n{combined}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_temp_dir;

    fn make_direct_env(tag: &str, with_extras: bool) -> (PathBuf, LarpPaths) {
        let root = test_temp_dir(&format!("launch-{tag}"));
        let (bin, game) = (root.join("bin"), root.join("GameDump"));
        fs::create_dir_all(&bin).unwrap(); fs::create_dir_all(&game).unwrap();
        if with_extras { for d in ["dlss", "fsr", "shader-replace"] { fs::create_dir_all(bin.join(d)).unwrap(); } fs::write(root.join("controls.ini"), b"").unwrap(); }
        fs::write(bin.join("larp.exe"), b"").unwrap(); fs::write(game.join("game_scarlett_master.exe"), b"").unwrap();
        let paths = LarpPaths::from_root(root.clone());
        paths.write_game_dir(&game).unwrap();
        (root, paths)
    }
    #[test] fn builds_launch_ps1_plan_with_series_s_and_intro_switches() {
        let root = test_temp_dir("launch-ps1");
        fs::create_dir_all(root.join("bin")).unwrap(); fs::write(root.join("bin/launch.ps1"), "param([switch]$Intro, [switch]$SeriesS)\n").unwrap();
        let paths = LarpPaths::from_root(root.clone());
        let plan = build_launch_plan(&paths, ConsoleProfile::SeriesX, true, Some(60), Some(3000)).unwrap();
        assert!(plan.program == Path::new("powershell.exe") && plan.args.contains(&"-NoProfile".into()) && plan.args.contains(&"-NonInteractive".into()));
        assert!(!plan.args.contains(&"-SeriesS".into()) && !plan.args.contains(&"-Intro".into()) && !plan.direct_log_capture);
        let plan2 = build_launch_plan(&paths, ConsoleProfile::SeriesS, false, None, None).unwrap();
        assert!(plan2.args.contains(&"-SeriesS".into()) && plan2.args.contains(&"-Intro".into()));
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn builds_direct_larp_exe_fallback_plan_when_launch_ps1_is_absent() {
        let (root, paths) = make_direct_env("direct", true);
        let plan = build_launch_plan(&paths, ConsoleProfile::SeriesS, true, Some(40), Some(2500)).unwrap();
        assert_eq!((plan.program, plan.direct_log_capture, plan.args[0].as_str()), (root.join("bin/larp.exe"), true, "run"));
        for arg in ["--execute", "--console", "series-s", "--stream-budget", "2500", "-skipToIIS"] { assert!(plan.args.contains(&arg.to_owned())); }
        assert!(plan.env.iter().any(|(k, v)| *k == "LARP_FRAME_RATE" && v == "40") && plan.env.iter().any(|(k, v)| *k == "LARP_SKIP_INTRO" && v == "1"));
        for key in ["LARP_DLSS_PATH", "LARP_FSR_PATH", "LARP_SHADER_REPLACE", "LARP_CONTROLS_INI"] { assert!(plan.env.iter().any(|(k, _)| *k == key)); }
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn direct_larp_exe_omits_skip_intro_env_when_disabled_and_sets_one_when_enabled() {
        let (root, paths) = make_direct_env("skip-intro", false);
        let p0 = build_launch_plan(&paths, ConsoleProfile::SeriesX, false, None, None).unwrap();
        assert!(!p0.env.iter().any(|(k, _)| *k == "LARP_SKIP_INTRO") && !p0.args.contains(&"-skipToIIS".into()));
        let p1 = build_launch_plan(&paths, ConsoleProfile::SeriesX, true, None, None).unwrap();
        assert!(p1.env.iter().any(|(k, v)| *k == "LARP_SKIP_INTRO" && v == "1") && p1.args.contains(&"-skipToIIS".into()));
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn parses_error_logs_and_matches_known_exit_code_hints() {
        let root = test_temp_dir("launch-errlog");
        let (err_log, play_log) = (root.join("play.log.err"), root.join("play.log"));
        fs::write(&err_log, "\nError: D3D12 device removed (0x887A0005)\n  reason: DXGI_ERROR_DEVICE_REMOVED\n").unwrap();
        let lines = collect_error_lines(&err_log, &play_log, &[]);
        assert!(lines.len() == 2 && lines[0].contains("0x887A0005"));
        for code in [-2005270523, -1073740791, -1073741819, -2147483645, 78] { assert!(diagnostic_hint(code, &[]).is_some(), "expected hint for exit code {code}"); }
        fs::write(&err_log, "").unwrap(); fs::write(&play_log, "info: startup\nError: no replacement shaders: none of these folders exists\n").unwrap();
        let fb = collect_error_lines(&err_log, &play_log, &[]);
        assert!(fb.len() == 1 && fb[0].contains("no replacement shaders") && diagnostic_hint(1, &fb).unwrap().contains("shader-replace"));
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn read_log_tail_limits_lines() {
        let root = test_temp_dir("launch-tail");
        let log = root.join("play.log");
        fs::write(&log, (1..=50).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
        assert_eq!(read_log_tail(&log, 5), "line 46\nline 47\nline 48\nline 49\nline 50");
        let _ = fs::remove_dir_all(&root);
    }
    #[test] fn format_elapsed_handles_seconds_minutes_and_hours() {
        for (s, exp) in [(0.0, "0s"), (42.9, "42s"), (60.0, "1m 0s"), (386.0, "6m 26s"), (3600.0, "1h 0m"), (4379.0, "1h 12m")] { assert_eq!(format_elapsed(s), exp); }
    }
    #[test] fn parses_host_telemetry_fps_and_pending_pipelines() {
        let mut st = LaunchState::new();
        st.push_line("settings   the title's first settings apply: resolution=1920x1080".into());
        assert_eq!((&st.phase, st.status_line.as_str()), (&LaunchPhase::Running, "Game running"));
        st.push_line("INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (min 12.0), 11 draws/frame; dropped per frame: 0 without a host pipeline (52535 being made), 0 indirect executions; the card about 6% busy".into());
        assert_eq!((&st.phase, st.status_line.as_str()), (&LaunchPhase::CompilingShaders("52,535 pipelines".into()), "60.0 fps · 16.7 ms · GPU 6% · 52,535 pipelines building"));
        st.push_line("INFO larp_gpu::host: 59.8 fps, 16.7 ms/frame, 120 draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect executions; the card about 42% busy".into());
        assert_eq!((&st.phase, st.status_line.as_str()), (&LaunchPhase::Running, "59.8 fps · 16.7 ms · GPU 42%"));
    }
    #[test] fn parses_tasklist_csv_pid_output() {
        assert_eq!(parse_tasklist_csv_pid("\"larp.exe\",\"12345\",\"Console\",\"1\",\"1,234 K\"\r\n"), Some(12345));
        for s in ["INFO: No tasks are running which match the specified criteria.\r\n", "\"notepad.exe\",\"999\",\"Console\",\"1\",\"500 K\"\n", ""] { assert_eq!(parse_tasklist_csv_pid(s), None); }
    }
}
