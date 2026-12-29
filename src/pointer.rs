use eframe::egui::{Pos2, Vec2};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Move(Pos2),
    Click(Pos2),
    Wheel(i32),
}
#[derive(Default)]
pub struct Pointer {
    last: Option<(usize, Instant, Pos2)>,
    open: u8,
    aimed: Option<Instant>,
    cursor: Option<Pos2>,
    hold: Option<(Instant, Pos2, Pos2, u8, bool)>,
    pending: Option<Action>,
}
impl Pointer {
    pub fn take(&mut self) -> Option<Action> {
        self.pending.take()
    }
    // All coordinates normalized to the camera. Freeze aim during contact.
    pub fn update(&mut self, time: Instant, sample: Option<(usize, Pos2, Pos2, f32, bool)>) {
        self.pending = None;
        let Some((id, tip, palm, gap, pointing)) = sample else {
            *self = Self::default();
            return;
        };
        if self.last.is_none_or(|(old, t, p)| {
            old != id
                || time.saturating_duration_since(t) > Duration::from_millis(115)
                || palm.distance(p) > 0.12
        }) {
            *self = Self::default();
        }
        self.last = Some((id, time, palm));
        if let Some((start, origin, mut anchor, count, mut moved)) = self.hold.take() {
            let elapsed = time.saturating_duration_since(start);
            moved |= palm.distance(origin) > 0.063;
            // Do not require the index to be straight in the first release frame.
            // A tap begins with a confirmed point and ends when the fingers separate.
            if gap >= 0.56 {
                if !moved && count >= 2 && (28..=450).contains(&elapsed.as_millis()) {
                    self.pending = self.cursor.map(Action::Click);
                }
                self.open = 0;
                return;
            }
            if moved && elapsed >= Duration::from_millis(240) && (palm.y - anchor.y).abs() > 0.052 {
                self.pending = Some(Action::Wheel(if palm.y < anchor.y { 120 } else { -120 }));
                anchor = palm;
            }
            self.hold = Some((
                start,
                origin,
                anchor,
                count.saturating_add(u8::from(gap < 0.39)),
                moved,
            ));
        } else if gap < 0.37 {
            if self
                .aimed
                .take()
                .is_some_and(|t| time.saturating_duration_since(t) <= Duration::from_millis(185))
            {
                self.hold = Some((time, palm, palm, 1, false));
            }
            self.open = 0;
        } else if pointing && gap >= 0.49 {
            self.open = self.open.saturating_add(1);
            if self.open >= 3 {
                self.aimed = Some(time);
            }
            let target = ((tip - Pos2::new(0.16, 0.12)) / Vec2::new(0.68, 0.76))
                .clamp(Vec2::ZERO, Vec2::splat(1.))
                .to_pos2();
            let pos = self.cursor.map_or(target, |old| {
                let d = old.distance(target);
                if d < 0.0012 {
                    old
                } else {
                    old.lerp(target, (0.28 + d * 12.).min(0.98))
                }
            });
            self.cursor = Some(pos);
            if self.open >= 2 {
                self.pending = Some(Action::Move(pos));
            }
        } else if gap >= 0.65 {
            self.open = 0;
        }
    }
}

pub fn apply(action: Action) -> bool {
    use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
    // Only physical gestures enter here. No IPC coordinates or model actions.
    unsafe {
        if [
            VK_LBUTTON, VK_RBUTTON, VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN,
        ]
        .iter()
        .any(|key| GetAsyncKeyState(*key as i32) < 0)
        {
            return false;
        }
        let input = |flags, data| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    mouseData: data,
                    ..Default::default()
                },
            },
        };
        if let Action::Wheel(n) = action {
            return SendInput(
                1,
                &input(MOUSEEVENTF_WHEEL, n as u32),
                size_of::<INPUT>() as i32,
            ) == 1;
        }
        let (Action::Move(at) | Action::Click(at)) = action else {
            return false;
        };
        let x = (at.x * (GetSystemMetrics(SM_CXSCREEN) - 1) as f32).round() as i32;
        let y = (at.y * (GetSystemMetrics(SM_CYSCREEN) - 1) as f32).round() as i32;
        if matches!(action, Action::Move(_)) {
            return SetCursorPos(x, y) != 0;
        }
        let mut current = windows_sys::Win32::Foundation::POINT::default();
        if GetCursorPos(&mut current) == 0 || current.x != x || current.y != y {
            return false;
        }
        let pair = [input(MOUSEEVENTF_LEFTDOWN, 0), input(MOUSEEVENTF_LEFTUP, 0)];
        let sent = SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32);
        if sent == 1 {
            SendInput(1, &pair[1], size_of::<INPUT>() as i32);
        }
        sent == 2
    }
}

#[test]
fn one_click_only_after_deliberate_release() {
    let mut p = Pointer::default();
    let mut now = Instant::now();
    let mut feed = |gap: f32, y: f32, id: usize| {
        now += Duration::from_millis(33);
        p.update(
            now,
            (id < 2).then_some((id, Pos2::new(0.5, 0.5), Pos2::new(0.5, y), gap, true)),
        );
        let result = p.take();
        assert_eq!(p.take(), None);
        result
    };
    for _ in 0..3 {
        feed(1., 0.5, 0);
    }
    for _ in 0..2 {
        feed(0.1, 0.5, 0);
    }
    assert!(matches!(feed(1., 0.5, 0), Some(Action::Click(_))));
    for _ in 0..3 {
        feed(1., 0.5, 0);
    }
    feed(0.1, 0.5, 0);
    for _ in 0..7 {
        assert_eq!(feed(0.1, 0.6, 0), None);
    }
    assert_eq!(feed(0.1, 0.6, 0), Some(Action::Wheel(-120)));
    assert_eq!(feed(1., 0.5, 0), None);
    for id in [1, 2] {
        for _ in 0..3 {
            feed(1., 0.5, 0);
        }
        for _ in 0..2 {
            feed(0.1, 0.5, 0);
        }
        assert_eq!(feed(0.1, 0.5, id), None);
        assert_eq!(feed(1., 0.5, 0), None);
    }
}

#[test]
fn narrow_point_moves_but_one_frame_contact_cannot_click() {
    let mut p = Pointer::default();
    let t = Instant::now();
    for (i, gap) in [0.55, 0.55, 0.55, 0.12, 0.8].into_iter().enumerate() {
        p.update(
            t + Duration::from_millis(i as u64 * 33),
            Some((0, Pos2::new(0.5, 0.4), Pos2::new(0.5, 0.6), gap, true)),
        );
        assert_eq!(matches!(p.take(), Some(Action::Move(_))), i == 1 || i == 2);
    }
}

#[test]
fn bent_release_with_small_knuckle_motion_is_a_tap() {
    let mut p = Pointer::default();
    let t = Instant::now();
    for (i, gap) in [0.9, 0.9, 0.8, 0.64, 0.31, 0.19, 0.29, 0.59, 0.8]
        .into_iter()
        .enumerate()
    {
        let palm = Pos2::new(0.5, if i >= 5 { 0.545 } else { 0.5 });
        p.update(
            t + Duration::from_millis(33 * i as u64),
            Some((0, Pos2::new(0.5, 0.35), palm, gap, i < 3)),
        );
        assert_eq!(matches!(p.take(), Some(Action::Click(_))), i == 7);
    }
}
