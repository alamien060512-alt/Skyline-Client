//! On-screen controls for Android. Fingers are tracked individually from raw touch events, so
//! walking, looking and jumping work at the same time.

use crate::game::Touch;
use crate::qol::inventory::HOTBAR;
use crate::qol::keybinds::Action;
use egui::{Align2, Color32, Event, Pos2, Rect, TouchPhase, Vec2, pos2};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Stick,
    Jump,
    Look { start: Pos2, since: f64, moved: bool, mining: bool },
    /// Button or hotbar taps, already handled when the finger landed.
    Done,
}

#[derive(Default)]
pub struct TouchState {
    pub touch: Touch,
    /// Camera drag since the last frame, in points.
    pub look: Vec2,
    pub press: Vec<Action>,
    pub release: Vec<Action>,
    pub open_mods: bool,
    pub open_menu: bool,
    pub open_chat: bool,
    pub open_inventory: bool,
    fingers: HashMap<u64, (Role, Pos2)>,
}

const STICK: f32 = 78.0;
const HOLD: f64 = 0.28;
const SLOP: f32 = 16.0;

struct Layout {
    stick: Pos2,
    jump: Pos2,
    sneak: Pos2,
    mods: Pos2,
    menu: Pos2,
    chat: Pos2,
    bag: Pos2,
    hotbar: Rect,
}

impl Layout {
    fn new(s: Rect) -> Self {
        let bar = super::hud::hotbar_rect(s);
        Self {
            stick: pos2(s.left() + 110.0, s.bottom() - 120.0),
            jump: pos2(s.right() - 80.0, s.bottom() - 130.0),
            sneak: pos2(s.right() - 170.0, s.bottom() - 90.0),
            mods: pos2(s.right() - 40.0, s.top() + 100.0),
            menu: pos2(s.center().x - 26.0, s.top() + 26.0),
            chat: pos2(s.center().x + 26.0, s.top() + 26.0),
            bag: pos2(bar.right() + 32.0, bar.center().y),
            hotbar: bar,
        }
    }
}

impl TouchState {
    /// Forgets every finger, for example when a menu opens.
    pub fn reset(&mut self) {
        let mining = self.fingers.values().any(|f| matches!(f.0, Role::Look { mining: true, .. }));
        let sneak = self.touch.sneak;
        *self = Self { touch: Touch { sneak, ..Default::default() }, ..Default::default() };
        if mining {
            self.release.push(Action::Attack);
        }
    }

    fn start(&mut self, l: &Layout, at: Pos2, now: f64) -> Role {
        const SLOTS: [Action; HOTBAR] =
            [Action::Slot1, Action::Slot2, Action::Slot3, Action::Slot4, Action::Slot5, Action::Slot6, Action::Slot7, Action::Slot8, Action::Slot9];
        let near = |p: Pos2, r: f32| at.distance(p) <= r * 1.2;
        if near(l.jump, 38.0) {
            return Role::Jump;
        }
        if near(l.sneak, 30.0) {
            self.touch.sneak ^= true;
        } else if near(l.mods, 24.0) {
            self.open_mods = true;
        } else if near(l.menu, 20.0) {
            self.open_menu = true;
        } else if near(l.chat, 20.0) {
            self.open_chat = true;
        } else if near(l.bag, 22.0) {
            self.open_inventory = true;
        } else if l.hotbar.contains(at) {
            let i = ((at.x - l.hotbar.left()) / l.hotbar.width() * HOTBAR as f32) as usize;
            let a = SLOTS[i.min(HOTBAR - 1)];
            self.press.push(a);
            self.release.push(a);
        } else if near(l.stick, STICK * 1.1) {
            return Role::Stick;
        } else {
            return Role::Look { start: at, since: now, moved: false, mining: false };
        }
        Role::Done
    }

    fn event(&mut self, l: &Layout, id: u64, phase: TouchPhase, pos: Pos2, now: f64) {
        match phase {
            TouchPhase::Start => {
                let role = self.start(l, pos, now);
                self.fingers.insert(id, (role, pos));
            }
            TouchPhase::Move => {
                let Some((role, last)) = self.fingers.get_mut(&id) else { return };
                if let Role::Look { start, moved, .. } = role {
                    *moved |= start.distance(pos) > SLOP;
                    self.look += pos - *last;
                }
                *last = pos;
            }
            TouchPhase::End | TouchPhase::Cancel => match self.fingers.remove(&id) {
                Some((Role::Look { mining: true, .. }, _)) => self.release.push(Action::Attack),
                // A tap hits an entity if one is targeted and uses the item otherwise.
                Some((Role::Look { moved: false, .. }, _)) if phase == TouchPhase::End => {
                    self.press.push(Action::Use);
                    self.release.push(Action::Use);
                }
                _ => {}
            },
        }
    }

    /// Reads this frame's fingers and draws the controls below other UI.
    pub fn show(&mut self, ctx: &egui::Context) {
        let s = ctx.content_rect();
        let l = Layout::new(s);
        self.look = Vec2::ZERO;
        self.press.clear();
        self.release.clear();
        (self.open_mods, self.open_menu, self.open_chat, self.open_inventory) = (false, false, false, false);
        let (events, now) = ctx.input(|i| (i.events.clone(), i.time));
        for e in events {
            if let Event::Touch { id, phase, pos, .. } = e {
                self.event(&l, id.0, phase, pos, now);
            }
        }
        let (mut stick, mut knob) = (Vec2::ZERO, Vec2::ZERO);
        self.touch.sprint = false;
        self.touch.jump = false;
        for (role, at) in self.fingers.values_mut() {
            match role {
                Role::Stick => {
                    let d = (*at - l.stick) / STICK;
                    stick = if d.length() > 1.0 { d.normalized() } else { d };
                    knob = stick * 60.0;
                    // Pushing past the rim sprints.
                    self.touch.sprint = d.y < -1.25;
                }
                Role::Jump => self.touch.jump = true,
                Role::Look { since, moved: false, mining, .. } if !*mining && now - *since > HOLD => {
                    *mining = true;
                    self.press.push(Action::Attack);
                }
                _ => {}
            }
        }
        self.touch.stick = glam::Vec2::new(stick.x, -stick.y);

        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("touch")));
        let button = |at: Pos2, r: f32, label: &str, on: bool| {
            p.circle(at, r, Color32::from_white_alpha(if on { 90 } else { 36 }), (1.5, Color32::from_white_alpha(120)));
            p.text(at, Align2::CENTER_CENTER, label, super::theme::font(r * 0.55), Color32::WHITE);
        };
        p.circle(l.stick, STICK, Color32::from_white_alpha(20), (1.5, Color32::from_white_alpha(90)));
        p.circle_filled(l.stick + knob, 30.0, Color32::from_white_alpha(110));
        button(l.jump, 38.0, "Jump", self.touch.jump);
        button(l.sneak, 30.0, "Sneak", self.touch.sneak);
        button(l.mods, 24.0, "Mods", false);
        button(l.menu, 20.0, "II", false);
        button(l.chat, 20.0, "Chat", false);
        button(l.bag, 22.0, "Inv", false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    #[test]
    fn fingers_are_independent() {
        let s = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 420.0));
        let l = Layout::new(s);
        let mut t = TouchState::default();
        t.event(&l, 1, TouchPhase::Start, l.stick, 0.0);
        t.event(&l, 2, TouchPhase::Start, pos2(600.0, 150.0), 0.0);
        t.event(&l, 3, TouchPhase::Start, l.jump, 0.0);
        t.event(&l, 1, TouchPhase::Move, l.stick - vec2(0.0, 60.0), 0.1);
        t.event(&l, 2, TouchPhase::Move, pos2(640.0, 150.0), 0.1);
        assert_eq!(t.look, vec2(40.0, 0.0), "only the look finger turns the camera");
        t.event(&l, 2, TouchPhase::End, pos2(640.0, 150.0), 0.2);
        assert!(t.press.is_empty(), "a drag is not a tap");
        t.event(&l, 4, TouchPhase::Start, pos2(500.0, 100.0), 0.3);
        t.event(&l, 4, TouchPhase::End, pos2(500.0, 100.0), 0.35);
        assert_eq!(t.press, [Action::Use]);
        assert_eq!(t.fingers.len(), 2);
        t.event(&l, 5, TouchPhase::Start, l.hotbar.left_center() + vec2(2.0, 0.0), 0.4);
        assert_eq!(t.press.last(), Some(&Action::Slot1));
    }
}
