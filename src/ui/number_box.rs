//! A number that changes when dragged left or right, as in Blender or DaVinci
//! Resolve: small steps, ten times smaller with Ctrl held. A click opens it
//! for typing.

use std::ops::RangeInclusive;

use eframe::egui::{self, emath};

const HINT: &str = "Drag left or right to change, hold Ctrl for finer steps. Click to type.";

/// Drag distance that crosses the whole range of a control, in points.
const POINTS_ACROSS_RANGE: f64 = 400.0;
/// Longest drag for a single step, in points, so that short ranges react.
const MAX_POINTS_PER_STEP: f64 = 8.0;
const FINE: f64 = 0.1;

/// How far a drag moves a value.
#[derive(Debug, Clone, Copy)]
pub enum Steps {
    /// Even steps, none smaller than `unit` unless Ctrl is held.
    Linear { span: f64, unit: f64 },
    /// Steps of about 1 % of the value. `decades` is the range's width, and
    /// `smallest` the least change the control can show.
    Log { decades: f64, smallest: f64 },
    /// Whole numbers; Ctrl cannot split them.
    Whole { span: f64 },
}

impl Steps {
    /// Steps over `range` for a value shown with `digits` decimals.
    pub fn over(range: &RangeInclusive<f64>, digits: usize, log: bool) -> Self {
        let unit = 10.0_f64.powi(-(digits as i32));
        if log {
            Self::Log {
                decades: (range.end() / range.start()).log10(),
                smallest: unit * 0.01,
            }
        } else {
            Self::Linear {
                span: range.end() - range.start(),
                unit,
            }
        }
    }

    /// The step at `value`, and how many steps one point of dragging makes.
    fn at(self, value: f64, fine: bool) -> (f64, f64) {
        let finer = if fine { FINE } else { 1.0 };
        let (step, per_point) = match self {
            Self::Linear { span, unit } => {
                let per_point = span / POINTS_ACROSS_RANGE;
                (round_step(per_point).max(unit) * finer, per_point * finer)
            }
            Self::Log { decades, smallest } => {
                let step = magnitude(value.abs().max(smallest)) * 0.01 * finer;
                // At most 1 % per point: a planet's mass spans six decades.
                let across_range = decades * std::f64::consts::LN_10 / POINTS_ACROSS_RANGE;
                let per_point = value.abs() * across_range.min(0.01);
                (step.max(smallest), per_point * finer)
            }
            Self::Whole { span } => (1.0, span / POINTS_ACROSS_RANGE * finer),
        };
        (step, (per_point / step).max(1.0 / MAX_POINTS_PER_STEP))
    }
}

/// The power of ten at or below `value`.
fn magnitude(value: f64) -> f64 {
    // The margin keeps a 0.01 that came from an f32 in its own decade.
    10.0_f64.powf((value.log10() + 1.0e-6).floor())
}

/// The largest of 1, 2 or 5 times a power of ten that is not above `value`.
fn round_step(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let magnitude = magnitude(value);
    [5.0, 2.0, 1.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step <= value * 1.000_001)
        .unwrap_or(magnitude)
}

/// `value` moved by `count` steps along multiples of `step`. A value between
/// two multiples first moves to the next one in the direction of the drag.
fn stepped(value: f64, step: f64, count: f64) -> f64 {
    // Far above the rounding of an f32, far below a visible part of a step.
    const ON_MULTIPLE: f64 = 1.0e-3;
    let position = value / step;
    let from = if count > 0.0 {
        (position + ON_MULTIPLE).floor()
    } else {
        (position - ON_MULTIPLE).ceil()
    };
    let decimals = (-step.log10()).ceil().max(0.0) as usize;
    emath::round_to_decimals((from + count) * step, decimals)
}

/// `value` with `digits` decimals, or up to two more if it was set that
/// precisely, so that a fine step always shows.
pub fn format_number(value: f64, digits: usize) -> String {
    let digits = (digits..=digits + 2)
        .find(|digits| {
            let rounding = (emath::round_to_decimals(value, *digits) - value).abs();
            rounding <= value.abs() * 1.0e-6 + 1.0e-9
        })
        .unwrap_or(digits);
    format!("{value:.digits$}")
}

/// Reads what [`format_number`] and a suffix produce, with or without the
/// suffix, and accepts a decimal comma.
pub fn parse_number(text: &str, suffix: &str) -> Option<f64> {
    let text = text.trim();
    let number = text.strip_suffix(suffix.trim()).unwrap_or(text);
    number
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '−' => '-',
            ',' => '.',
            c => c,
        })
        .collect::<String>()
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
}

/// What [`number_box`] returns.
pub struct NumberBox {
    pub response: egui::Response,
    /// Whether the value changed. The response also reports every typed key.
    pub changed: bool,
}

/// Shows `value` in a box that can be dragged or typed into. Typed numbers
/// count once confirmed; Escape drops them.
pub fn number_box(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: RangeInclusive<f64>,
    steps: Steps,
    format: impl Fn(f64) -> String,
    parse: impl Fn(&str) -> Option<f64>,
) -> NumberBox {
    let before = *value;
    let typing = ui.memory(|memory| memory.has_focus(ui.next_auto_id()));
    // egui does the click and the typing. Its own dragging has one speed and
    // counts up and down as well, so it gets a speed of zero.
    let arrow_key_step = if typing {
        steps.at(before, false).0
    } else {
        0.0
    };
    let response = ui.add(
        egui::DragValue::new(value)
            .speed(arrow_key_step)
            .range(range.clone())
            .clamp_existing_to_range(false)
            .update_while_editing(false)
            .custom_formatter(|value, _| format(value))
            .custom_parser(parse),
    );

    // The part of a step dragged so far, kept so that slow drags add up.
    let part_id = response.id.with("part of a step");
    if response.drag_started() {
        ui.data_mut(|data| data.remove::<f64>(part_id));
    }
    if response.dragged() {
        // On a Mac, Ctrl with a click is a right click.
        let fine = ui.input(|input| input.modifiers.ctrl || input.modifiers.command);
        let (step, per_point) = steps.at(before, fine);
        let part = ui.data(|data| data.get_temp::<f64>(part_id)).unwrap_or(0.0);
        let moved = part + f64::from(response.drag_delta().x) * per_point;
        // The margin makes up for the rounding of the parts added so far.
        let count = (moved + moved.signum() * 1.0e-3).trunc();
        ui.data_mut(|data| data.insert_temp(part_id, moved - count));
        if count != 0.0 {
            *value = stepped(before, step, count).clamp(*range.start(), *range.end());
        }
    }
    NumberBox {
        changed: *value != before,
        response,
    }
}

/// Shows `tip` and how the box works on hover, but not over a drag.
pub fn hint(response: egui::Response, tip: &str) -> egui::Response {
    if response.is_pointer_button_down_on() || response.has_focus() {
        response
    } else {
        response.on_hover_text(format!("{tip}\n\n{HINT}"))
    }
}

/// Leaves the box without taking over the text in it.
pub fn stop_typing(ui: &egui::Ui, id: egui::Id) {
    ui.memory_mut(|memory| memory.surrender_focus(id));
    ui.data_mut(|data| data.remove::<String>(id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, pos2, vec2};

    const TILT: RangeInclusive<f64> = 0.0..=90.0;

    /// One box on a screen of its own, fed one batch of events per frame.
    struct Screen {
        ctx: egui::Context,
        value: f64,
        range: RangeInclusive<f64>,
        steps: Steps,
        changes: usize,
        time: f64,
    }

    impl Screen {
        fn new(value: f64, range: RangeInclusive<f64>, digits: usize, log: bool) -> Self {
            let steps = Steps::over(&range, digits, log);
            let mut screen = Self {
                ctx: egui::Context::default(),
                value,
                range,
                steps,
                changes: 0,
                time: 0.0,
            };
            screen.frame(Modifiers::NONE, vec![]);
            screen
        }

        fn frame(&mut self, modifiers: Modifiers, events: Vec<Event>) {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(self.time),
                modifiers,
                events,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let number = number_box(
                        ui,
                        &mut self.value,
                        self.range.clone(),
                        self.steps,
                        |value| format!("{} AU", format_number(value, 2)),
                        |text| parse_number(text, " AU"),
                    );
                    self.changes += usize::from(number.changed);
                });
            });
        }

        fn button(&mut self, at: Pos2, pressed: bool, modifiers: Modifiers) {
            let event = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.frame(modifiers, vec![Event::PointerMoved(at), event]);
        }

        fn drag(&mut self, by: egui::Vec2, modifiers: Modifiers) {
            let start = pos2(20.0, 18.0);
            self.button(start, true, modifiers);
            for part in 1..=10 {
                let at = start + by * (part as f32 / 10.0);
                self.frame(modifiers, vec![Event::PointerMoved(at)]);
            }
            self.button(start + by, false, modifiers);
        }

        fn click(&mut self) {
            self.button(pos2(20.0, 18.0), true, Modifiers::NONE);
            self.button(pos2(20.0, 18.0), false, Modifiers::NONE);
            self.frame(Modifiers::NONE, vec![]);
        }

        fn press(&mut self, key: Key) {
            let event = Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            self.frame(Modifiers::NONE, vec![event]);
            self.frame(Modifiers::NONE, vec![]);
        }
    }

    #[test]
    fn a_drag_raises_to_the_right_and_lowers_to_the_left() {
        let mut screen = Screen::new(0.5, 0.0..=1.0, 2, false);
        screen.drag(vec2(80.0, 0.0), Modifiers::NONE);
        assert!((screen.value - 0.7).abs() < 1e-9, "{}", screen.value);
        screen.drag(vec2(-80.0, 0.0), Modifiers::NONE);
        assert!((screen.value - 0.5).abs() < 1e-9, "{}", screen.value);
        assert!(screen.changes > 2, "{}", screen.changes);
    }

    #[test]
    fn ctrl_makes_the_steps_ten_times_finer() {
        let mut screen = Screen::new(0.5, 0.0..=1.0, 2, false);
        screen.drag(vec2(80.0, 0.0), Modifiers::CTRL);
        assert!((screen.value - 0.52).abs() < 1e-9, "{}", screen.value);
    }

    #[test]
    fn dragging_up_or_down_changes_nothing() {
        let mut screen = Screen::new(0.5, 0.0..=1.0, 2, false);
        screen.drag(vec2(0.0, 60.0), Modifiers::NONE);
        assert_eq!((screen.value, screen.changes), (0.5, 0));
    }

    #[test]
    fn a_drag_stays_in_range() {
        let mut screen = Screen::new(80.0, TILT, 1, false);
        screen.drag(vec2(500.0, 0.0), Modifiers::NONE);
        assert_eq!(screen.value, 90.0);
    }

    #[test]
    fn log_steps_follow_the_size_of_the_value() {
        let steps = Steps::over(&(0.01..=50.0), 2, true);
        assert!((steps.at(1.0, false).0 - 0.01).abs() < 1e-12);
        assert!((steps.at(f64::from(0.01_f32), false).0 - 1e-4).abs() < 1e-12);
        assert!((steps.at(30.0, false).0 - 0.1).abs() < 1e-12);
        assert!((steps.at(30.0, true).0 - 0.01).abs() < 1e-12);
    }

    #[test]
    fn whole_numbers_step_by_one_even_with_ctrl() {
        for fine in [false, true] {
            let (step, per_point) = Steps::Whole { span: 9.0 }.at(4.0, fine);
            assert_eq!((step, per_point), (1.0, 1.0 / MAX_POINTS_PER_STEP));
        }
    }

    #[test]
    fn steps_land_on_round_numbers_in_the_direction_of_the_drag() {
        assert_eq!(stepped(0.3827, 0.01, 1.0), 0.39);
        assert_eq!(stepped(0.3827, 0.01, -1.0), 0.38);
        assert_eq!(stepped(f64::from(0.35_f32), 0.01, 1.0), 0.36);
        assert_eq!(stepped(f64::from(0.35_f32), 0.01, -1.0), 0.34);
        assert_eq!(stepped(23.4, 0.2, 2.0), 23.8);
    }

    #[test]
    fn typing_counts_once_confirmed() {
        let mut screen = Screen::new(1.0, 0.01..=50.0, 2, true);
        screen.click();
        // Opening the box selects its text, so typing replaces it.
        screen.frame(Modifiers::NONE, vec![Event::Text("2,5".into())]);
        assert_eq!(screen.value, 1.0);
        screen.press(Key::Enter);
        assert_eq!((screen.value, screen.changes), (2.5, 1));

        screen.click();
        screen.frame(Modifiers::NONE, vec![Event::Text("9".into())]);
        screen.press(Key::Escape);
        assert_eq!((screen.value, screen.changes), (2.5, 1));
    }

    #[test]
    fn numbers_show_extra_decimals_only_when_set_that_precisely() {
        assert_eq!(format_number(f64::from(0.35_f32), 2), "0.35");
        assert_eq!(format_number(f64::from(1.524_f32), 2), "1.524");
        assert_eq!(format_number(0.382_71, 2), "0.38");
        assert_eq!(format_number(-28.6, 0), "-28.6");
    }

    #[test]
    fn numbers_read_back_with_their_unit() {
        assert_eq!(parse_number("1.52 AU", " AU"), Some(1.52));
        assert_eq!(parse_number(" 1,52", " AU"), Some(1.52));
        assert_eq!(parse_number("−12°", "°"), Some(-12.0));
        assert_eq!(parse_number("far", " AU"), None);
        assert_eq!(parse_number("inf", " AU"), None);
    }
}
