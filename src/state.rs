use std::collections::HashSet;

/// Operating mode of the Sensel top strip (vendor HID Feature Report ID 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneMode {
    /// Top strip behaves as normal multi-touch touchpad surface (ID 3 = 0).
    Touchpad,
    /// Top strip behaves as TrackPoint Left/Middle/Right buttons (ID 3 = 1).
    TrackPoint,
}

impl ZoneMode {
    pub fn feature_value(self) -> u8 {
        match self {
            ZoneMode::Touchpad => 0,
            ZoneMode::TrackPoint => 1,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ZoneMode::Touchpad => "touchpad (top zone off)",
            ZoneMode::TrackPoint => "trackpoint (top zone on)",
        }
    }
}

/// When to switch from TrackPoint mode back to Touchpad mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchTiming {
    /// Switch as soon as the touchpad surface is touched or moved.
    OnTouch,
    /// Wait until the finger lifts from the touchpad surface.
    OnLift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub timing: SwitchTiming,
    /// Ignore touchpad events for this many ms after TrackPoint activity
    /// so accidental palm/thumb brushes while using the nub do not turn off buttons.
    pub trackpoint_grace_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timing: SwitchTiming::OnTouch,
            trackpoint_grace_ms: 250,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    TrackPointMotion {
        now_ms: u64,
    },
    TrackPointButton {
        code: u16,
        pressed: bool,
        now_ms: u64,
    },
    TouchpadTouch {
        pressed: bool,
        now_ms: u64,
    },
    TouchpadMotion {
        now_ms: u64,
    },
    SystemResume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    SetZone(ZoneMode),
}

/// Pure state machine deciding whether the Sensel top TrackPoint button zone
/// should be enabled or disabled.
#[derive(Debug)]
pub struct Controller {
    config: Config,
    mode: ZoneMode,
    buttons_held: HashSet<u16>,
    last_trackpoint_ms: Option<u64>,
    pending_off: bool,
}

impl Controller {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            mode: ZoneMode::Touchpad,
            buttons_held: HashSet::new(),
            last_trackpoint_ms: None,
            pending_off: false,
        }
    }

    pub fn mode(&self) -> ZoneMode {
        self.mode
    }

    pub fn handle(&mut self, event: Event) -> Action {
        match event {
            Event::TrackPointMotion { now_ms } => {
                self.last_trackpoint_ms = Some(now_ms);
                self.pending_off = false;
                if self.mode != ZoneMode::TrackPoint {
                    self.mode = ZoneMode::TrackPoint;
                    Action::SetZone(ZoneMode::TrackPoint)
                } else {
                    Action::None
                }
            }
            Event::TrackPointButton {
                code,
                pressed,
                now_ms,
            } => {
                if pressed {
                    self.buttons_held.insert(code);
                } else {
                    self.buttons_held.remove(&code);
                }
                self.last_trackpoint_ms = Some(now_ms);
                self.pending_off = false;
                if self.mode != ZoneMode::TrackPoint {
                    self.mode = ZoneMode::TrackPoint;
                    Action::SetZone(ZoneMode::TrackPoint)
                } else {
                    Action::None
                }
            }
            Event::TouchpadTouch { pressed, now_ms } => {
                if self.mode != ZoneMode::TrackPoint {
                    return Action::None;
                }
                if !self.buttons_held.is_empty() || self.in_grace_window(now_ms) {
                    return Action::None;
                }
                match self.config.timing {
                    SwitchTiming::OnTouch => {
                        if pressed {
                            self.mode = ZoneMode::Touchpad;
                            self.pending_off = false;
                            Action::SetZone(ZoneMode::Touchpad)
                        } else {
                            Action::None
                        }
                    }
                    SwitchTiming::OnLift => {
                        if pressed {
                            self.pending_off = true;
                            Action::None
                        } else if self.pending_off {
                            self.pending_off = false;
                            self.mode = ZoneMode::Touchpad;
                            Action::SetZone(ZoneMode::Touchpad)
                        } else {
                            Action::None
                        }
                    }
                }
            }
            Event::TouchpadMotion { now_ms } => {
                if self.mode != ZoneMode::TrackPoint {
                    return Action::None;
                }
                if !self.buttons_held.is_empty() || self.in_grace_window(now_ms) {
                    return Action::None;
                }
                match self.config.timing {
                    SwitchTiming::OnTouch => {
                        self.mode = ZoneMode::Touchpad;
                        self.pending_off = false;
                        Action::SetZone(ZoneMode::Touchpad)
                    }
                    SwitchTiming::OnLift => {
                        self.pending_off = true;
                        Action::None
                    }
                }
            }
            Event::SystemResume => Action::SetZone(self.mode),
        }
    }

    fn in_grace_window(&self, now_ms: u64) -> bool {
        match self.last_trackpoint_ms {
            Some(last) => now_ms.saturating_sub(last) < self.config.trackpoint_grace_ms,
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_in_touchpad_mode() {
        let ctrl = Controller::new(Config::default());
        assert_eq!(ctrl.mode(), ZoneMode::Touchpad);
        assert_eq!(ZoneMode::Touchpad.feature_value(), 0);
        assert_eq!(ZoneMode::TrackPoint.feature_value(), 1);
    }

    #[test]
    fn trackpoint_motion_enables_zone_indefinitely() {
        let mut ctrl = Controller::new(Config::default());
        assert_eq!(
            ctrl.handle(Event::TrackPointMotion { now_ms: 100 }),
            Action::SetZone(ZoneMode::TrackPoint)
        );
        // Repeated motion stays in TrackPoint mode without redundant writes.
        assert_eq!(
            ctrl.handle(Event::TrackPointMotion { now_ms: 200 }),
            Action::None
        );
        // TrackPoint buttons long after motion still stay in TrackPoint mode.
        assert_eq!(
            ctrl.handle(Event::TrackPointButton {
                code: 272,
                pressed: true,
                now_ms: 60_000,
            }),
            Action::None
        );
        assert_eq!(ctrl.mode(), ZoneMode::TrackPoint);
    }

    #[test]
    fn touchpad_touch_disables_zone_after_grace_window() {
        let mut ctrl = Controller::new(Config::default());
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_000 });

        // Accidental brush within 250ms grace window is ignored.
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 1_100,
            }),
            Action::None
        );
        assert_eq!(ctrl.mode(), ZoneMode::TrackPoint);

        // Once grace window passes, touching touchpad switches back to Touchpad mode.
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 1_300,
            }),
            Action::SetZone(ZoneMode::Touchpad)
        );
        assert_eq!(ctrl.mode(), ZoneMode::Touchpad);
    }

    #[test]
    fn touchpad_motion_catches_touch_that_started_during_grace_window() {
        let mut ctrl = Controller::new(Config::default());
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_000 });

        // Touch began at 1100ms (inside grace window), then finger continues moving at 1300ms.
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 1_100,
            }),
            Action::None
        );
        assert_eq!(
            ctrl.handle(Event::TouchpadMotion { now_ms: 1_300 }),
            Action::SetZone(ZoneMode::Touchpad)
        );
    }

    #[test]
    fn never_disables_zone_while_trackpoint_button_is_held() {
        let mut ctrl = Controller::new(Config::default());
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_000 });
        ctrl.handle(Event::TrackPointButton {
            code: 274, // BTN_MIDDLE
            pressed: true,
            now_ms: 1_050,
        });

        // Even 10 seconds later, while middle button is held, touching touchpad does not switch.
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 11_000,
            }),
            Action::None
        );
        assert_eq!(ctrl.mode(), ZoneMode::TrackPoint);

        // Release button, wait past grace window, then touchpad touch switches cleanly.
        ctrl.handle(Event::TrackPointButton {
            code: 274,
            pressed: false,
            now_ms: 11_100,
        });
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 11_400,
            }),
            Action::SetZone(ZoneMode::Touchpad)
        );
    }

    #[test]
    fn on_lift_mode_waits_for_finger_release() {
        let mut ctrl = Controller::new(Config {
            timing: SwitchTiming::OnLift,
            trackpoint_grace_ms: 250,
        });
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_000 });

        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: true,
                now_ms: 1_500,
            }),
            Action::None
        );
        assert_eq!(ctrl.mode(), ZoneMode::TrackPoint);

        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: false,
                now_ms: 1_650,
            }),
            Action::SetZone(ZoneMode::Touchpad)
        );
    }

    #[test]
    fn on_lift_cancelled_if_trackpoint_used_before_release() {
        let mut ctrl = Controller::new(Config {
            timing: SwitchTiming::OnLift,
            trackpoint_grace_ms: 250,
        });
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_000 });
        ctrl.handle(Event::TouchpadTouch {
            pressed: true,
            now_ms: 1_500,
        });
        // User moves TrackPoint again before releasing touchpad.
        ctrl.handle(Event::TrackPointMotion { now_ms: 1_550 });
        assert_eq!(
            ctrl.handle(Event::TouchpadTouch {
                pressed: false,
                now_ms: 1_900,
            }),
            Action::None
        );
        assert_eq!(ctrl.mode(), ZoneMode::TrackPoint);
    }

    #[test]
    fn system_resume_reapplies_current_mode() {
        let mut ctrl = Controller::new(Config::default());
        assert_eq!(
            ctrl.handle(Event::SystemResume),
            Action::SetZone(ZoneMode::Touchpad)
        );
        ctrl.handle(Event::TrackPointMotion { now_ms: 100 });
        assert_eq!(
            ctrl.handle(Event::SystemResume),
            Action::SetZone(ZoneMode::TrackPoint)
        );
    }
}
