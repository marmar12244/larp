//! Zero-dependency native XInput controller poller for launcher UI navigation.

use std::time::{Duration, Instant};

const STICK_DEADZONE: i16 = 8000;
const REPEAT_INITIAL: Duration = Duration::from_millis(320);
const REPEAT_INTERVAL: Duration = Duration::from_millis(110);
const SCROLL_MAX_PX: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadAction { PrevTab, NextTab, Up, Down, Left, Right, Confirm, Back, Save, Play }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawPadState { pub buttons: u16, pub lx: i16, pub ly: i16, pub ry: i16 }
#[derive(Clone, Debug, Default)]
pub struct GamepadFrame { pub connected: bool, pub scroll_y: f32, pub actions: Vec<GamepadAction> }
#[derive(Default)]
pub struct GamepadPoller { prev_buttons: u16, dir_next: [Option<Instant>; 4] }

impl GamepadPoller {
    pub fn new() -> Self { Self::default() }
    pub fn reset(&mut self) { self.prev_buttons = 0; self.dir_next = [None; 4]; }
    pub fn poll(&mut self, now: Instant) -> GamepadFrame { self.process_raw_state(read_xinput(), now) }
    pub fn process_raw_state(&mut self, state: Option<RawPadState>, now: Instant) -> GamepadFrame {
        let Some(raw) = state else { self.reset(); return GamepadFrame::default(); };
        let (mut actions, rising) = (Vec::new(), raw.buttons & !self.prev_buttons);
        self.prev_buttons = raw.buttons;
        for (mask, act) in [(0x0100, GamepadAction::PrevTab), (0x0200, GamepadAction::NextTab), (0x1000, GamepadAction::Confirm), (0x2000, GamepadAction::Back), (0x8000, GamepadAction::Save), (0x0010, GamepadAction::Play)] {
            if (rising & mask) != 0 { actions.push(act); }
        }
        let dirs = [
            ((raw.buttons & 0x0001) != 0 || raw.ly > STICK_DEADZONE, GamepadAction::Up),
            ((raw.buttons & 0x0002) != 0 || raw.ly < -STICK_DEADZONE, GamepadAction::Down),
            ((raw.buttons & 0x0004) != 0 || raw.lx < -STICK_DEADZONE, GamepadAction::Left),
            ((raw.buttons & 0x0008) != 0 || raw.lx > STICK_DEADZONE, GamepadAction::Right),
        ];
        for (i, (held, act)) in dirs.into_iter().enumerate() {
            if !held { self.dir_next[i] = None; continue; }
            match self.dir_next[i] {
                None => { actions.push(act); self.dir_next[i] = Some(now + REPEAT_INITIAL); }
                Some(next) if now >= next => { actions.push(act); self.dir_next[i] = Some(now + REPEAT_INTERVAL); }
                Some(_) => {}
            }
        }
        let scroll_y = if raw.ry.unsigned_abs() > STICK_DEADZONE as u16 {
            ((raw.ry.unsigned_abs() as f32 - STICK_DEADZONE as f32) / (32767.0 - STICK_DEADZONE as f32)).clamp(0.0, 1.0)
                * SCROLL_MAX_PX
                * if raw.ry > 0 { 1.0 } else { -1.0 }
        } else { 0.0 };
        GamepadFrame { connected: true, scroll_y, actions }
    }
}

#[cfg(windows)]
fn read_xinput() -> Option<RawPadState> {
    use std::sync::OnceLock;
    #[repr(C)] #[derive(Default)] struct XInputGamepad { buttons: u16, lt: u8, rt: u8, lx: i16, ly: i16, rx: i16, ry: i16 }
    #[repr(C)] #[derive(Default)] struct XInputState { packet: u32, pad: XInputGamepad }
    type GetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
    #[link(name = "kernel32")] unsafe extern "system" {
        fn LoadLibraryA(name: *const core::ffi::c_char) -> *mut core::ffi::c_void;
        fn GetProcAddress(module: *mut core::ffi::c_void, name: *const core::ffi::c_char) -> *const core::ffi::c_void;
    }
    static FN: OnceLock<Option<GetStateFn>> = OnceLock::new();
    let get_state = (*FN.get_or_init(|| unsafe {
        for dll in [c"xinput1_4.dll", c"xinput1_3.dll", c"xinput9_1_0.dll"] {
            let h = LoadLibraryA(dll.as_ptr());
            if !h.is_null() { let p = GetProcAddress(h, c"XInputGetState".as_ptr()); if !p.is_null() { return Some(core::mem::transmute::<*const core::ffi::c_void, GetStateFn>(p)); } }
        }
        None
    }))?;
    for idx in 0..4 {
        let mut st = XInputState::default();
        if unsafe { get_state(idx, &mut st) } == 0 { return Some(RawPadState { buttons: st.pad.buttons, lx: st.pad.lx, ly: st.pad.ly, ry: st.pad.ry }); }
    }
    None
}
#[cfg(not(windows))]
fn read_xinput() -> Option<RawPadState> { None }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn disconnected_returns_false_and_no_actions() { let f = GamepadPoller::new().process_raw_state(None, Instant::now()); assert!(!f.connected && f.actions.is_empty() && f.scroll_y == 0.0); }
    #[test] fn stick_deadzone_ignores_drift_and_triggers_beyond_threshold() {
        let (mut p, t0) = (GamepadPoller::new(), Instant::now());
        let drift = p.process_raw_state(Some(RawPadState { lx: 5000, ly: -8000, ry: 8000, ..Default::default() }), t0);
        assert!(drift.connected && drift.actions.is_empty() && drift.scroll_y == 0.0);
        let active = p.process_raw_state(Some(RawPadState { ly: 20000, ry: -20000, ..Default::default() }), t0);
        assert!(active.actions == vec![GamepadAction::Up] && active.scroll_y < 0.0);
    }
    #[test] fn left_stick_and_dpad_cover_all_four_directions() {
        let t0 = Instant::now();
        for (state, expected) in [
            (RawPadState { buttons: 0x0001, ..Default::default() }, GamepadAction::Up),
            (RawPadState { buttons: 0x0002, ..Default::default() }, GamepadAction::Down),
            (RawPadState { buttons: 0x0004, ..Default::default() }, GamepadAction::Left),
            (RawPadState { buttons: 0x0008, ..Default::default() }, GamepadAction::Right),
            (RawPadState { ly: 16000, ..Default::default() }, GamepadAction::Up),
            (RawPadState { ly: -16000, ..Default::default() }, GamepadAction::Down),
            (RawPadState { lx: -16000, ..Default::default() }, GamepadAction::Left),
            (RawPadState { lx: 16000, ..Default::default() }, GamepadAction::Right),
        ] {
            let mut p = GamepadPoller::new();
            assert_eq!(p.process_raw_state(Some(state), t0).actions, vec![expected]);
        }
    }
    #[test] fn right_stick_scrolls_up_positive_and_down_negative() {
        let (mut p, t0) = (GamepadPoller::new(), Instant::now());
        let up = p.process_raw_state(Some(RawPadState { ry: i16::MAX, ..Default::default() }), t0);
        assert!((up.scroll_y - SCROLL_MAX_PX).abs() < 0.01);
        let down = p.process_raw_state(Some(RawPadState { ry: i16::MIN, ..Default::default() }), t0);
        assert!((down.scroll_y + SCROLL_MAX_PX).abs() < 0.01);
    }
    #[test] fn button_rising_edge_fires_once_until_released() {
        let (mut p, t0, a) = (GamepadPoller::new(), Instant::now(), Some(RawPadState { buttons: 0x1000, ..Default::default() }));
        assert_eq!(p.process_raw_state(a, t0).actions, vec![GamepadAction::Confirm]);
        assert!(p.process_raw_state(a, t0 + Duration::from_millis(50)).actions.is_empty());
        assert!(p.process_raw_state(Some(RawPadState::default()), t0 + Duration::from_millis(100)).actions.is_empty());
        assert_eq!(p.process_raw_state(a, t0 + Duration::from_millis(150)).actions, vec![GamepadAction::Confirm]);
    }
    #[test] fn directional_hold_repeats_after_initial_and_repeat_delays() {
        let (mut p, t0, down) = (GamepadPoller::new(), Instant::now(), Some(RawPadState { buttons: 0x0002, ..Default::default() }));
        assert_eq!(p.process_raw_state(down, t0).actions, vec![GamepadAction::Down]);
        assert!(p.process_raw_state(down, t0 + Duration::from_millis(200)).actions.is_empty());
        assert_eq!(p.process_raw_state(down, t0 + Duration::from_millis(320)).actions, vec![GamepadAction::Down]);
        assert!(p.process_raw_state(down, t0 + Duration::from_millis(380)).actions.is_empty());
        assert_eq!(p.process_raw_state(down, t0 + Duration::from_millis(430)).actions, vec![GamepadAction::Down]);
    }
}
