//! The control grammar of the instrument-panel UI.
//!
//! Every authoring control is one call: `slider_row` / `int_row` / `angle_row`
//! / `toggle_row` return whether the value changed, and render units, a number
//! box to drag or type in, a modified-vs-default dot, and double-click-to-reset
//! for free. Adding a new
//! parameter to the app = one row here + its existing uniform mapping.

use eframe::egui::{self, Align, Color32, Frame, Layout, RichText, Stroke, text::LayoutJob};

use std::ops::RangeInclusive;

use super::number_box::{self, NumberBox, Steps};
use super::theme;
use crate::gases;

/// Parameters for one slider/toggle row (single source of truth per control).
#[derive(Clone, Copy)]
pub struct Param {
    pub label: &'static str,
    pub tip: &'static str,
    /// Default value; drives the modified-dot and double-click reset.
    pub default: f32,
    pub digits: usize,
    pub suffix: &'static str,
    pub log: bool,
    /// Left out while the controls are simple.
    pub advanced: bool,
}

impl Param {
    pub const fn new(label: &'static str, tip: &'static str, default: f32) -> Self {
        Self {
            label,
            tip,
            default,
            digits: 2,
            suffix: "",
            log: false,
            advanced: false,
        }
    }
    /// A control that only shows among the advanced ones.
    pub const fn advanced(label: &'static str, tip: &'static str, default: f32) -> Self {
        let mut param = Self::new(label, tip, default);
        param.advanced = true;
        param
    }
    pub const fn with(mut self, digits: usize, suffix: &'static str) -> Self {
        self.digits = digits;
        self.suffix = suffix;
        self
    }
    pub const fn log_scale(mut self) -> Self {
        self.log = true;
        self
    }
}

/// Which controls the panel shows, and what it leaves out.
#[derive(Clone, Copy)]
struct Level {
    advanced: bool,
    /// Controls left out although they differ from their default.
    hidden_changes: usize,
}

fn level_id() -> egui::Id {
    egui::Id::new("control level")
}

/// Sets the level for the rows that follow in this frame.
pub fn begin_controls(ui: &egui::Ui, advanced: bool) {
    let level = Level {
        advanced,
        hidden_changes: 0,
    };
    ui.data_mut(|data| data.insert_temp(level_id(), level));
}

/// How many controls were left out since [`begin_controls`] although they
/// differ from their default.
pub fn hidden_changes(ui: &egui::Ui) -> usize {
    ui.data(|data| data.get_temp::<Level>(level_id()))
        .map_or(0, |level| level.hidden_changes)
}

/// Whether to leave out an advanced control. Counts it if it is `modified`.
pub fn leave_out(ui: &egui::Ui, modified: bool) -> bool {
    ui.data_mut(|data| {
        // Rows outside the control panel always show.
        let Some(mut level) = data.get_temp::<Level>(level_id()) else {
            return false;
        };
        if level.advanced {
            return false;
        }
        level.hidden_changes += usize::from(modified);
        data.insert_temp(level_id(), level);
        true
    })
}

fn is_modified(value: f32, default: f32) -> bool {
    (value - default).abs() > 1e-4 * default.abs().max(1.0)
}

/// Label text with a trailing accent dot when the value differs from default.
fn param_label(label: &str, modified: bool) -> LayoutJob {
    let mut job = LayoutJob::single_section(
        label.to_owned(),
        egui::TextFormat {
            color: theme::TEXT,
            font_id: egui::FontId::proportional(12.0),
            ..Default::default()
        },
    );
    if modified {
        job.append(
            "  ●",
            0.0,
            egui::TextFormat {
                color: theme::ACCENT,
                font_id: egui::FontId::proportional(8.0),
                ..Default::default()
            },
        );
    }
    job
}

/// Least width of a number box, so that labels line up below each other.
const NUMBER_WIDTH: f32 = 60.0;
/// The same next to an AUTO box, which leaves less room.
const NUMBER_WIDTH_AUTO: f32 = 40.0;

/// Lays out one control line, centred on the height of its number box. Plain
/// `horizontal` starts out lower and leaves the slider above the text.
pub fn control_line<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let text = ui.text_style_height(&egui::TextStyle::Button);
    let height = (text + 2.0 * ui.spacing().button_padding.y).max(ui.spacing().interact_size.y);
    let size = egui::vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), content)
        .inner
}

/// What a drag, a typed number or a double-click did to a row.
#[derive(Clone, Copy, PartialEq)]
enum RowEdit {
    None,
    Changed,
    /// Double-clicked: back to the default.
    Reset,
}

/// The parts of a slider row that do not depend on the kind of value.
struct Row<'a> {
    range: RangeInclusive<f64>,
    steps: Steps,
    log: bool,
    label: egui::WidgetText,
    tip: &'a str,
    number_width: f32,
}

/// Slider, number box and label in one line. The slider sweeps the range, the
/// box makes small steps (see [`number_box`]).
fn slider_and_number(
    ui: &mut egui::Ui,
    value: &mut f64,
    row: Row,
    format: impl Fn(f64) -> String,
    parse: impl Fn(&str) -> Option<f64>,
) -> RowEdit {
    let Row {
        range,
        steps,
        log,
        label,
        tip,
        number_width,
    } = row;
    control_line(ui, |ui| {
        ui.spacing_mut().interact_size.x = number_width;
        let mut slider = egui::Slider::new(value, range.clone())
            .show_value(false)
            // Showing a slider must not change a planet: URANUS tilts 97.8°.
            .clamping(egui::SliderClamping::Edits)
            .logarithmic(log);
        if matches!(steps, Steps::Whole { .. }) {
            slider = slider.integer();
        }
        let slider = ui.add(slider).on_hover_text(tip);
        let NumberBox {
            response: number,
            changed: number_changed,
        } = number_box::number_box(ui, value, range, steps, format, parse);
        let number = number_box::hint(number, tip);
        let label = ui
            .add(
                egui::Label::new(label)
                    .selectable(false)
                    .sense(egui::Sense::click()),
            )
            .on_hover_text(tip);

        // A slider reports drags only, so its double-click is read directly.
        let slider_double_clicked = slider.enabled()
            && slider.contains_pointer()
            && ui.input(|input| {
                input
                    .pointer
                    .button_double_clicked(egui::PointerButton::Primary)
            });
        if slider_double_clicked || number.double_clicked() || label.double_clicked() {
            // The first of the two clicks opened the box for typing.
            number_box::stop_typing(ui, number.id);
            RowEdit::Reset
        } else if slider.changed() || number_changed {
            RowEdit::Changed
        } else {
            RowEdit::None
        }
    })
}

/// [`slider_and_number`] with the units and look of a [`Param`].
fn param_row(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: RangeInclusive<f64>,
    modified: bool,
    p: Param,
    number_width: f32,
) -> RowEdit {
    slider_and_number(
        ui,
        value,
        Row {
            steps: Steps::over(&range, p.digits, p.log),
            range,
            log: p.log,
            label: param_label(p.label, modified).into(),
            tip: p.tip,
            number_width,
        },
        |value| {
            // Only a value someone set has decimals worth adding.
            let number = if modified {
                number_box::format_number(value, p.digits)
            } else {
                format!("{value:.*}", p.digits)
            };
            format!("{number}{}", p.suffix)
        },
        |text| number_box::parse_number(text, p.suffix),
    )
}

fn widen(range: &RangeInclusive<f32>) -> RangeInclusive<f64> {
    f64::from(*range.start())..=f64::from(*range.end())
}

/// Float slider with units, modified dot, double-click reset. Returns changed.
pub fn slider_row(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    p: Param,
) -> bool {
    let modified = is_modified(*value, p.default);
    if p.advanced && leave_out(ui, modified) {
        return false;
    }
    let mut shown = f64::from(*value);
    match param_row(ui, &mut shown, widen(&range), modified, p, NUMBER_WIDTH) {
        RowEdit::None => false,
        RowEdit::Changed => {
            *value = shown as f32;
            true
        }
        RowEdit::Reset => {
            *value = p.default;
            modified
        }
    }
}

/// Slider over a physics-derived value: shows the model's `auto` value while
/// unset, dragging overrides it, and the AUTO box or a double-click hands
/// control back to the model. Returns changed.
pub fn override_row(
    ui: &mut egui::Ui,
    value: &mut Option<f32>,
    auto: f32,
    range: RangeInclusive<f32>,
    p: Param,
) -> bool {
    if p.advanced && leave_out(ui, value.is_some()) {
        return false;
    }
    let mut changed = false;
    control_line(ui, |ui| {
        let mut is_auto = value.is_none();
        if ui
            .checkbox(
                &mut is_auto,
                RichText::new("AUTO").small().color(theme::TEXT_DIM),
            )
            .on_hover_text("Use the physics model's value")
            .changed()
        {
            *value = if is_auto { None } else { Some(auto) };
            changed = true;
        }
        let mut shown = f64::from(value.unwrap_or(auto).clamp(*range.start(), *range.end()));
        match param_row(
            ui,
            &mut shown,
            widen(&range),
            value.is_some(),
            p,
            NUMBER_WIDTH_AUTO,
        ) {
            RowEdit::None => {}
            RowEdit::Changed => {
                *value = Some(shown as f32);
                changed = true;
            }
            RowEdit::Reset => {
                changed |= value.is_some();
                *value = None;
            }
        }
    });
    changed
}

/// Integer slider variant. Returns changed.
pub fn int_row(ui: &mut egui::Ui, value: &mut i32, range: RangeInclusive<i32>, p: Param) -> bool {
    let modified = is_modified(*value as f32, p.default);
    if p.advanced && leave_out(ui, modified) {
        return false;
    }
    let mut shown = f64::from(*value);
    let range = f64::from(*range.start())..=f64::from(*range.end());
    let edit = slider_and_number(
        ui,
        &mut shown,
        Row {
            steps: Steps::Whole {
                span: range.end() - range.start(),
            },
            range,
            log: false,
            label: param_label(p.label, modified).into(),
            tip: p.tip,
            number_width: NUMBER_WIDTH,
        },
        |value| format!("{value:.0}"),
        |text| number_box::parse_number(text, "").map(f64::round),
    );
    match edit {
        RowEdit::None => false,
        RowEdit::Changed => {
            *value = shown.round() as i32;
            true
        }
        RowEdit::Reset => {
            *value = p.default as i32;
            modified
        }
    }
}

/// Slider over a radians-stored angle, displayed in degrees. Returns changed.
pub fn angle_row(
    ui: &mut egui::Ui,
    radians: &mut f32,
    range_deg: RangeInclusive<f32>,
    p: Param,
) -> bool {
    let p = p.with(0, "°");
    let modified = is_modified(radians.to_degrees(), p.default.to_degrees());
    if p.advanced && leave_out(ui, modified) {
        return false;
    }
    let mut deg = f64::from(radians.to_degrees());
    match param_row(ui, &mut deg, widen(&range_deg), modified, p, NUMBER_WIDTH) {
        RowEdit::None => false,
        RowEdit::Changed => {
            *radians = (deg as f32).to_radians();
            true
        }
        RowEdit::Reset => {
            *radians = p.default;
            modified
        }
    }
}

/// Logarithmic slider over a gas's share of the air. Returns changed.
pub fn share_row(
    ui: &mut egui::Ui,
    share: &mut f32,
    range: RangeInclusive<f32>,
    label: &str,
    tip: &str,
) -> bool {
    let range = widen(&range);
    let mut shown = f64::from(*share);
    let edit = slider_and_number(
        ui,
        &mut shown,
        Row {
            // Four decimals allow steps down to 1 ppm.
            steps: Steps::over(&range, 4, true),
            range,
            log: true,
            label: RichText::new(label).color(theme::TEXT).into(),
            tip,
            number_width: NUMBER_WIDTH,
        },
        gases::format_share,
        gases::parse_share,
    );
    if edit == RowEdit::Changed {
        *share = shown as f32;
    }
    edit == RowEdit::Changed
}

/// Number box for a random seed: one seed per step. Returns changed.
pub fn seed_box(ui: &mut egui::Ui, seed: &mut u32, tip: &str) -> bool {
    let mut shown = f64::from(*seed);
    let NumberBox { response, changed } = number_box::number_box(
        ui,
        &mut shown,
        0.0..=f64::from(u32::MAX),
        Steps::Whole { span: 0.0 },
        |value| format!("{value:.0}"),
        |text| number_box::parse_number(text, "").map(f64::round),
    );
    number_box::hint(response, tip);
    if changed {
        *seed = shown as u32;
    }
    changed
}

/// Checkbox row with full-strength label. Returns changed.
pub fn toggle_row(ui: &mut egui::Ui, value: &mut bool, label: &str, tip: &str) -> bool {
    ui.checkbox(value, RichText::new(label).color(theme::TEXT))
        .on_hover_text(tip)
        .changed()
}

/// [`toggle_row`] that only shows among the advanced controls.
pub fn advanced_toggle_row(
    ui: &mut egui::Ui,
    value: &mut bool,
    default: bool,
    label: &str,
    tip: &str,
) -> bool {
    !leave_out(ui, *value != default) && toggle_row(ui, value, label, tip)
}

/// Wrapped row of small chips (segmented selector). Returns the clicked id.
pub fn chip_bar<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    options: &[(T, &'static str)],
    selected: T,
) -> Option<T> {
    ui.horizontal_wrapped(|ui| chips(ui, options, selected))
        .inner
}

/// The chips of [`chip_bar`] placed in the caller's layout, so several groups
/// can share one wrapping row.
pub fn chips<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    options: &[(T, &'static str)],
    selected: T,
) -> Option<T> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.x = 4.0;
    for (id, label) in options {
        if toggle_chip(ui, label, *id == selected).clicked() {
            picked = Some(*id);
        }
    }
    picked
}

/// One small chip, lit while `on`.
pub fn toggle_chip(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let color = if on { theme::TEXT } else { theme::TEXT_DIM };
    let text = RichText::new(label).small().color(color);
    ui.add(egui::Button::selectable(on, text))
}

/// Uppercase micro-caps section header (the only grouping device — no rules).
pub fn section_header(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .small()
            .color(theme::TEXT_FAINT),
    );
    ui.add_space(3.0);
}

/// [`section_header`] of a section that holds advanced controls only.
pub fn advanced_header(ui: &mut egui::Ui, title: &str) {
    if !leave_out(ui, false) {
        section_header(ui, title);
    }
}

/// Secondary-tone inline label.
pub fn dim(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::TEXT_DIM));
}

/// Instrument readout: dim label left, monospace value right.
pub fn instrument_row(ui: &mut egui::Ui, label: &str, value: impl std::fmt::Display) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).small().color(theme::TEXT_FAINT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{value}"))
                    .monospace()
                    .size(12.0)
                    .color(theme::TEXT),
            );
        });
    });
}

/// Status lamp: `● LABEL`, lit in accent when active, faint otherwise.
pub fn lamp(ui: &mut egui::Ui, label: &str, active: bool) {
    let color = if active {
        theme::ACCENT
    } else {
        theme::TEXT_FAINT
    };
    ui.label(
        RichText::new(format!("● {label}"))
            .monospace()
            .size(10.5)
            .color(color),
    );
}

/// Small bordered key cap for shortcut lists and buttons.
pub fn key_cap(ui: &mut egui::Ui, key: &str) {
    Frame::new()
        .fill(theme::BG_RAISED)
        .stroke(Stroke::new(1.0_f32, theme::EDGE_STRONG))
        .corner_radius(3)
        .inner_margin(egui::Margin {
            left: 4,
            right: 4,
            top: 1,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.label(
                RichText::new(key)
                    .monospace()
                    .size(10.5)
                    .color(theme::TEXT_DIM),
            );
        });
}

/// Quiet explanation above the controls it is about, wrapped to the panel.
pub fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).small().color(theme::TEXT_DIM)).wrap());
    ui.add_space(4.0);
}

/// Accent-filled primary action button (functionalist: one per view).
pub fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let text = RichText::new(label).strong().color(theme::ACCENT_INK);
    ui.add_enabled(
        enabled,
        egui::Button::new(text)
            .fill(theme::ACCENT)
            .stroke(Stroke::new(1.0_f32, theme::ACCENT_DEEP))
            .corner_radius(3),
    )
}

/// Tinted callout box for warnings and notices (semantic + text, never hue alone).
pub fn callout(ui: &mut egui::Ui, glyph: &str, text: &str, color: Color32) {
    let tint = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 18);
    Frame::new()
        .fill(tint)
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).strong().color(color));
                // Wrap so a long notice cannot widen the inspector panel.
                ui.add(egui::Label::new(RichText::new(text).small().color(theme::TEXT_DIM)).wrap());
            });
        });
}

/// Floating HUD chip anchored inside `anchor_rect` (elevated, non-interactive).
///
/// `anchor_rect` must be the viewport canvas rect: an `Area` anchor resolves
/// against its *constrain rect*, which defaults to the whole screen — without
/// `constrain_to` the chips would sit on top of the top bar and status bar.
pub fn hud_chip(
    ctx: &egui::Context,
    id: egui::Id,
    anchor_rect: egui::Rect,
    anchor: egui::Align2,
    offset: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    let off = anchor.to_sign() * -offset;
    let area = egui::Area::new(id)
        .anchor(anchor, off)
        .constrain_to(anchor_rect)
        .movable(false)
        .interactable(false)
        .order(egui::Order::Foreground);
    area.show(ctx, |ui| {
        Frame::new()
            .fill(Color32::from_rgba_unmultiplied(
                theme::BG_RAISED.r(),
                theme::BG_RAISED.g(),
                theme::BG_RAISED.b(),
                216,
            ))
            .stroke(Stroke::new(1.0_f32, theme::EDGE))
            .corner_radius(4)
            .inner_margin(egui::Margin {
                left: 8,
                right: 8,
                top: 3,
                bottom: 3,
            })
            .show(ui, content);
    });
}

/// A running task: what it does and, where that is known, the `share` of it that
/// is done, from 0 to 1.
pub fn progress_notice(ui: &mut egui::Ui, text: &str, share: Option<f32>) {
    let label = |text: String| RichText::new(text).monospace().size(11.0);
    let row = ui.horizontal(|ui| {
        ui.spinner();
        ui.label(label(text.to_owned()).color(theme::TEXT));
        if let Some(share) = share {
            // Always as wide as 100%, so that the notice keeps its size.
            ui.label(label(format!("{:>3.0}%", share * 100.0)).color(theme::TEXT_DIM));
        }
    });
    if let Some(share) = share {
        const HEIGHT: f32 = 3.0;
        let size = egui::vec2(row.response.rect.width(), HEIGHT);
        let (track, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let mut done = track;
        done.set_width(track.width() * share.clamp(0.0, 1.0));
        ui.painter().rect_filled(track, 1, theme::EDGE_STRONG);
        ui.painter().rect_filled(done, 1, theme::ACCENT);
        ui.add_space(2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All widgets render headless without panicking and produce draw data.
    #[test]
    fn widget_vocabulary_renders_headless() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let runner = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                section_header(ui, "orbit & mass");
                let mut v = 1.0f32;
                slider_row(
                    ui,
                    &mut v,
                    0.1..=50.0,
                    Param::new("Distance", "tip", 1.0)
                        .with(2, " AU")
                        .log_scale(),
                );
                let mut i = 3i32;
                int_row(ui, &mut i, 0..=10, Param::new("Storms", "tip", 2.0));
                let mut rad = 0.5f32;
                angle_row(
                    ui,
                    &mut rad,
                    -180.0..=180.0,
                    Param::new("Sun Azimuth", "tip", -0.5),
                );
                let mut b = true;
                toggle_row(ui, &mut b, "Water", "tip");
                chip_bar(ui, &[(0u32, "ALL"), (1, "HEIGHT")], 0);
                instrument_row(ui, "Gravity", "9.81 m/s²");
                lamp(ui, "WEATHER", true);
                key_cap(ui, "N");
                primary_button(ui, "EXPORT TEXTURES", true);
                callout(ui, "!", "requires migration", theme::ACCENT);
            });
        });
        assert!(!runner.shapes.is_empty());
    }

    #[test]
    fn showing_a_slider_keeps_a_value_outside_its_range() {
        let ctx = egui::Context::default();
        let mut tilt = 97.8f32;
        let mut plates = 90i32;
        let mut changed = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                changed |= slider_row(ui, &mut tilt, 0.0..=90.0, Param::new("Tilt", "", 23.4));
                changed |= int_row(ui, &mut plates, 0..=40, Param::new("Plates", "", 0.0));
            });
        });
        assert_eq!((tilt, plates, changed), (97.8, 90, false));
    }

    /// The value of a slider row after a double-click at `x`, and the number
    /// of times the row reported a change afterwards.
    fn double_clicked_row(x: f32) -> (f32, usize) {
        let ctx = egui::Context::default();
        let at = egui::pos2(x, 19.0);
        let mut value = 0.8f32;
        let mut later_changes = 0;
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            vec![button(true)],
            vec![button(false)],
            vec![],
            vec![],
        ];
        for (frame, events) in frames.into_iter().enumerate() {
            let input = egui::RawInput {
                time: Some(frame as f64 * 0.05),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let param = Param::new("Size variety", "tip", 0.25);
                    let changed = slider_row(ui, &mut value, 0.0..=1.0, param);
                    later_changes += usize::from(changed && frame > 4);
                });
            });
        }
        (value, later_changes)
    }

    #[test]
    fn a_double_click_anywhere_on_a_row_resets_it() {
        for (part, x) in [("slider", 60.0), ("number", 140.0), ("label", 200.0)] {
            assert_eq!(double_clicked_row(x), (0.25, 0), "{part}");
        }
    }

    /// Shows one plain and two advanced rows; returns how many lines were
    /// drawn and how many changes were hidden.
    fn rows_at(advanced: bool) -> (usize, usize) {
        let ctx = egui::Context::default();
        let mut result = (0, 0);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                begin_controls(ui, advanced);
                let top = ui.cursor().top();
                slider_row(ui, &mut 0.5, 0.0..=1.0, Param::new("Mass", "", 0.5));
                let line = ui.cursor().top() - top;
                slider_row(ui, &mut 0.5, 0.0..=1.0, Param::advanced("Warp", "", 0.5));
                let changed = Param::advanced("Dust", "", 0.0);
                override_row(ui, &mut Some(0.5), 0.0, 0.0..=1.0, changed);
                let lines = (ui.cursor().top() - top) / line;
                result = (lines.round() as usize, hidden_changes(ui));
            });
        });
        result
    }

    #[test]
    fn simple_controls_leave_out_advanced_rows_and_count_the_changed_ones() {
        assert_eq!(rows_at(true), (3, 0));
        assert_eq!(rows_at(false), (1, 1));
    }

    #[test]
    fn double_click_reset_is_reported_as_change() {
        // Logic-level check of the modified predicate used by every row.
        assert!(!is_modified(1.0, 1.0));
        assert!(is_modified(1.2, 1.0));
        assert!(!is_modified(1.0 + 1e-6, 1.0));
    }

    /// HUD chips must stay inside the viewport rect they are given — never
    /// anchored to the whole window, where they would cover top-bar buttons.
    #[test]
    fn hud_chip_stays_inside_anchor_rect() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let anchor_rect =
            egui::Rect::from_min_max(egui::pos2(300.0, 120.0), egui::pos2(760.0, 580.0));
        let runner = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            },
            |ctx| {
                hud_chip(
                    ctx,
                    egui::Id::new("t_hud"),
                    anchor_rect,
                    egui::Align2::RIGHT_BOTTOM,
                    16.0,
                    |ui| {
                        ui.label("ZOOM 100%");
                    },
                );
            },
        );
        assert!(!runner.shapes.is_empty(), "chip produced no shapes");
        let slack = anchor_rect.expand(2.0); // stroke width tolerance
        for shape in &runner.shapes {
            let bounds = shape.shape.visual_bounding_rect();
            if !bounds.is_finite() {
                continue; // empty placeholder shapes report Rect::NOTHING
            }
            assert!(
                slack.contains_rect(bounds),
                "hud chip escaped its anchor rect: {bounds:?}"
            );
        }
    }
}
