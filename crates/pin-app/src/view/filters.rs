use eframe::egui::{self, Align, Layout, vec2};
use pin_core::Filter;

use super::controls;
use super::format;
use super::theme::Palette;
use crate::app::{App, Focus};

pub(super) const HEIGHT: f32 = 40.0;

impl App {
    pub(super) fn filters(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(14.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                for filter in Filter::ALL {
                    let active = filter == self.filter;
                    if controls::chip(ui, palette, format::filter_label(filter), active).clicked() {
                        self.set_filter(filter);
                        self.focus = Focus::Search;
                    }
                }
            },
        );
    }
}
