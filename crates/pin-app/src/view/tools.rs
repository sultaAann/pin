use eframe::egui::{
    self, Align, Color32, ComboBox, FontId, Frame, Key, Label, Layout, Margin, Modifiers, RichText,
    ScrollArea, Sense, TextEdit, TextFormat, text::LayoutJob, vec2,
};
use pin_core::tools::{Bytes, Param, Tool, ToolError, ToolForm, Value};
use pin_core::{Entry, EntryId, Secret, SecretId, VaultStatus};
use zeroize::Zeroizing;

use super::controls::{self, Pill};
use super::format;
use super::icons::Icon;
use super::preview::well;
use super::row::{self, ENTRY_HEIGHT, two_lines};
use super::text;
use super::theme::{CMD_KEY, Palette};
use crate::app::{App, Command, Focus, FormFocus, KeySource, OpenTool, ToolItem};

const LABEL_WIDTH: f32 = 96.0;
const CHOICE_WIDTH: f32 = 104.0;
const ROW_HEIGHT: f32 = 28.0;
const DATA_ROWS: usize = 3;
const RESULT_HEIGHT: f32 = 66.0;
/// More would only slow the window down; copying always takes the whole result.
const SHOWN_RESULT: usize = 4 * 1024;

/// What was done in the form in this frame.
enum Act {
    Edited,
    Fill(Target, EntryId),
    PickKey(SecretId),
    TypeKey,
    Unlock,
    Detect,
    Again,
}

/// A text field of the form.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Param(Param),
    Variable(usize),
}

struct FormUi<'a> {
    palette: &'a Palette,
    tool: Tool,
    item: ToolItem,
    /// The field that takes the keyboard focus now.
    focus: Option<Target>,
    recent: &'a [Entry],
    keys: &'a [Secret],
    vault: VaultStatus,
    typing: FormFocus,
    act: Option<Act>,
}

impl App {
    pub(super) fn tool_keys(
        &mut self,
        pressed: &impl Fn(Key, Modifiers) -> bool,
        shift: bool,
    ) -> Option<Command> {
        // There is no actions panel here, and the form must not take this as a plain Enter.
        pressed(Key::Enter, Modifiers::COMMAND);
        let (focus, naming) = self
            .tools
            .open
            .as_ref()
            .map_or((FormFocus::Outside, false), |open| {
                (open.focus, open.naming.is_some())
            });
        let escape = pressed(Key::Escape, Modifiers::NONE);
        // Shift+Enter breaks the line, and a focused drop-down opens with Enter.
        let own_enter = focus == FormFocus::Control || (focus == FormFocus::Lines && shift);
        let enter = !own_enter && pressed(Key::Enter, Modifiers::NONE);
        if naming {
            if escape && let Some(open) = &mut self.tools.open {
                open.naming = None;
                self.focus = Focus::Search;
            }
            return enter.then_some(Command::SavePreset);
        }
        if escape {
            if focus != FormFocus::Outside {
                self.focus = Focus::Search;
                return None;
            }
            return self.step_back();
        }
        if focus == FormFocus::Outside {
            if pressed(Key::ArrowUp, Modifiers::NONE) {
                self.select(self.selected.saturating_sub(1));
            }
            if pressed(Key::ArrowDown, Modifiers::NONE) {
                self.select(self.selected + 1);
            }
            if pressed(Key::Tab, Modifiers::NONE) {
                self.focus = Focus::Tool;
            }
            if pressed(Key::Backspace, Modifiers::COMMAND)
                && let Some(ToolItem::Preset(id)) =
                    self.tools.rows.get(self.selected).map(|row| row.item)
            {
                return Some(Command::DeletePreset(id));
            }
        }
        if pressed(Key::S, Modifiers::COMMAND) {
            self.name_preset();
            return None;
        }
        let open = self.tools.open.as_ref()?;
        let (tool, ready) = (open.form.tool(), open.result.is_ok());
        if tool == Tool::Decrypt && pressed(Key::D, Modifiers::COMMAND) {
            self.detect_settings();
        } else if tool.is_random() && pressed(Key::R, Modifiers::COMMAND) {
            self.run_tool_again();
        }
        (enter && ready).then_some(Command::CopyResult)
    }

    pub(super) fn tool_list(&mut self, ui: &mut egui::Ui, palette: &Palette) -> Option<Command> {
        self.open_tool();
        if self.tools.rows.is_empty() {
            super::empty(
                ui,
                palette,
                Icon::Search,
                "No Matching Tools",
                "Try uuid, hash, hmac, encrypt, decrypt or base64.",
                |_| {},
            );
            return None;
        }
        self.columns(ui, palette, Self::tool_rows, Self::tool_pane)
    }

    fn tool_rows(&mut self, ui: &mut egui::Ui, palette: &Palette) -> Option<Command> {
        let scroll = std::mem::take(&mut self.scroll_to_selected);
        let query = self.search_text().trim().to_owned();
        let mut clicked = None;
        let mut command = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    let is_preset = |item| matches!(item, ToolItem::Preset(_));
                    let mut last = None;
                    for (index, entry) in self.tools.rows.iter().enumerate() {
                        let preset = is_preset(entry.item);
                        if last != Some(preset) && (preset || last.is_some()) {
                            super::section(ui, palette, if preset { "Saved" } else { "Tools" });
                        }
                        last = Some(preset);
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), ENTRY_HEIGHT),
                            Sense::click(),
                        );
                        let selected = index == self.selected;
                        if scroll && selected {
                            response.scroll_to_me(None);
                        }
                        if ui.is_rect_visible(rect) {
                            let painter = ui.painter_at(rect);
                            let hovered = response.hovered();
                            row::background(&painter, rect, selected, hovered, palette);
                            row::tile(&painter, rect, icon(entry.tool), palette);
                            let title = text::highlighted(
                                &entry.name,
                                &query,
                                FontId::proportional(13.0),
                                palette.text,
                                palette.hit,
                            );
                            let right = rect.right() - 10.0;
                            two_lines(&painter, rect, right, title, entry.detail, palette);
                        }
                        if response.clicked() {
                            clicked = Some(index);
                        }
                        if let ToolItem::Preset(id) = entry.item {
                            response.context_menu(|ui| {
                                if ui.button("Delete Preset").clicked() {
                                    command = Some(Command::DeletePreset(id));
                                    ui.close();
                                }
                            });
                        }
                    }
                });
        });
        if let Some(index) = clicked {
            self.selected = index;
            self.focus = Focus::Tool;
            self.open_tool();
        }
        command
    }

    fn tool_pane(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let focus = self.take_focus(Focus::Tool);
        let Some(row) = self.tools.rows.get(self.selected) else {
            return;
        };
        let (name, detail) = (row.name.clone(), row.detail);
        let takes_key = |open: &OpenTool| open.form.bytes(Param::Key).is_some();
        if self.tools.open.as_ref().is_some_and(takes_key) {
            self.load_key_choices();
        }
        // Taken out while it is drawn, so that the rest of the app stays reachable.
        let Some(mut open) = self.tools.open.take() else {
            return;
        };
        let mut form = FormUi {
            palette,
            tool: open.form.tool(),
            item: open.item,
            focus: (focus && open.naming.is_none())
                .then(|| first_empty(&open.form))
                .flatten(),
            recent: &self.tools.recent,
            keys: self.tools.keys.as_deref().unwrap_or_default(),
            vault: self.vault_status,
            typing: FormFocus::Outside,
            act: None,
        };
        Frame::new()
            .inner_margin(Margin {
                left: 18,
                right: 18,
                top: 12,
                bottom: 14,
            })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                form.header(ui, &name, detail);
                ui.add_space(10.0);
                let below = RESULT_HEIGHT + 20.0 + 10.0;
                let height = (ui.available_height() - below).max(40.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt(("pin-tool", salt(open.item)))
                            .auto_shrink(false)
                            .show(ui, |ui| form.fields(ui, &mut open));
                    },
                );
                ui.add_space(10.0);
                if let Some(name) = &mut open.naming {
                    let replaces = self.tools.replaces_other(name, open.item);
                    form.naming(ui, name, focus, replaces);
                } else {
                    form.result(ui, &open);
                }
            });
        let (typing, act) = (form.typing, form.act);
        let search = egui::Id::unique(super::SEARCH_ID);
        let other = ui
            .memory(egui::Memory::focused)
            .is_some_and(|id| id != search);
        open.focus = if typing == FormFocus::Outside && other {
            FormFocus::Control
        } else {
            typing
        };
        self.tools.open = Some(open);
        match act {
            Some(Act::Edited) => self.tool_edited(),
            Some(Act::Fill(target, id)) => self.fill(target, id),
            Some(Act::PickKey(id)) => self.pick_key(id),
            Some(Act::TypeKey) => self.type_key(),
            Some(Act::Unlock) => self.unlock_for_key(),
            Some(Act::Detect) => self.detect_settings(),
            Some(Act::Again) => self.run_tool_again(),
            None => {}
        }
    }

    fn fill(&mut self, target: Target, id: EntryId) {
        let Some(text) = self.text_of(id) else {
            return;
        };
        if let Some(open) = &mut self.tools.open {
            let field = match target {
                Target::Param(param) => open.form.bytes_mut(param).map(|bytes| &mut bytes.text),
                Target::Variable(index) => open.form.variables.get_mut(index).map(|v| &mut v.value),
            };
            if let Some(field) = field {
                *field = text;
            }
        }
        self.tool_edited();
    }

    /// The buttons at the right of the footer in tools mode.
    pub(super) fn tool_footer(&self, ui: &mut egui::Ui, palette: &Palette) -> Option<Command> {
        let open = self.tools.open.as_ref()?;
        if open.naming.is_some() {
            controls::hint(ui, palette, "esc", "Cancel");
            ui.add_space(10.0);
            controls::hint(ui, palette, "\u{21A9}", "Save");
            return None;
        }
        let mut command = None;
        if open.result.is_ok() {
            let copy = Pill {
                icon: None,
                label: "Copy Result",
                keys: &["\u{21A9}"],
                strong: true,
                active: false,
            };
            if copy.show(ui, palette).clicked() {
                command = Some(Command::CopyResult);
            }
        }
        ui.add_space(6.0);
        controls::hint(ui, palette, "S", "Save Preset");
        controls::keycaps(ui, palette, &[CMD_KEY]);
        command
    }
}

impl FormUi<'_> {
    fn header(&mut self, ui: &mut egui::Ui, name: &str, detail: &str) {
        let palette = self.palette;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), ROW_HEIGHT),
            Layout::right_to_left(Align::Center),
            |ui| {
                let action = match self.tool {
                    Tool::Decrypt => Some(("Detect Settings", "D", Act::Detect)),
                    tool if tool.is_random() => Some(("New", "R", Act::Again)),
                    _ => None,
                };
                if let Some((label, key, act)) = action {
                    let pill = Pill {
                        icon: None,
                        label,
                        keys: &[CMD_KEY, key],
                        strong: false,
                        active: false,
                    };
                    if pill.show(ui, palette).clicked() {
                        self.act = Some(act);
                    }
                    ui.add_space(8.0);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let mut title = text::plain(name, 14.0, palette.text);
                    title.append(
                        detail,
                        8.0,
                        TextFormat::simple(FontId::proportional(11.5), palette.tertiary),
                    );
                    ui.add(Label::new(title).truncate());
                });
            },
        );
    }

    fn fields(&mut self, ui: &mut egui::Ui, open: &mut OpenTool) {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        controls::field_look(ui, self.palette, self.palette.border);
        // Left of the floating scroll bar.
        ui.set_width(ui.available_width() - 6.0);
        for index in 0..open.form.fields.len() {
            let param = open.form.fields[index].param;
            if !open.form.applies(param) {
                continue;
            }
            let bytes = open.form.len_of(param);
            match &mut open.form.fields[index].value {
                Value::Choice(chosen) => self.choice(ui, param, chosen),
                Value::Bytes(value) if param.is_secret() => {
                    self.key(ui, param, value, &open.key, bytes);
                }
                Value::Bytes(value) => self.bytes(ui, param, value, bytes),
            }
            if param == Param::Data {
                for index in 0..open.form.variables.len() {
                    let variable = &mut open.form.variables[index];
                    let name = format!("{{{}}}", variable.name);
                    self.row(ui, &name, None, |form, ui| {
                        let target = Target::Variable(index);
                        form.recent(ui, target);
                        form.text(ui, target, &mut variable.value, false, "");
                    });
                }
            }
        }
    }

    /// A line of the form: the label on the left, the controls from the right edge inwards.
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        bytes: Option<usize>,
        add: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let palette = self.palette;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(LABEL_WIDTH, ROW_HEIGHT),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(LABEL_WIDTH);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(if bytes.is_some() { 0.0 } else { 6.0 });
                    let label = RichText::new(label).size(12.0).color(palette.secondary);
                    ui.add(Label::new(label).truncate());
                    if let Some(bytes) = bytes {
                        ui.label(
                            RichText::new(byte_count(bytes))
                                .size(10.5)
                                .color(palette.tertiary),
                        );
                    }
                },
            );
            let width = ui.available_width();
            ui.allocate_ui_with_layout(
                vec2(width, ROW_HEIGHT),
                Layout::right_to_left(Align::Min),
                |ui| add(self, ui),
            );
        });
    }

    fn choice(&mut self, ui: &mut egui::Ui, param: Param, chosen: &mut usize) {
        let choices = param.choices(self.tool);
        self.row(ui, param.label(), None, |form, ui| {
            let selected = choices.get(*chosen).map_or("", |choice| choice.label);
            let width = ui.available_width();
            ComboBox::from_id_salt((salt(form.item), param.id()))
                .width(width)
                .selected_text(RichText::new(selected).size(12.5))
                .show_ui(ui, |ui| {
                    for (index, choice) in choices.iter().enumerate() {
                        if ui.selectable_value(chosen, index, choice.label).changed() {
                            form.act = Some(Act::Edited);
                        }
                    }
                });
        });
    }

    fn bytes(&mut self, ui: &mut egui::Ui, param: Param, value: &mut Bytes, bytes: Option<usize>) {
        self.row(ui, param.label(), bytes, |form, ui| {
            form.encoding(ui, param, value);
            let target = Target::Param(param);
            form.recent(ui, target);
            let hint = match param {
                Param::Namespace => "UUID, or dns, url, oid, x500",
                Param::Aad => "Optional",
                _ => "",
            };
            form.text(ui, target, &mut value.text, param == Param::Data, hint);
        });
    }

    fn encoding(&mut self, ui: &mut egui::Ui, param: Param, value: &mut Bytes) {
        let encodings = param.encodings(self.tool);
        if encodings.len() < 2 {
            return;
        }
        ComboBox::from_id_salt((salt(self.item), param.id(), "encoding"))
            .width(CHOICE_WIDTH)
            .selected_text(RichText::new(value.encoding.label()).size(12.5))
            .show_ui(ui, |ui| {
                for &encoding in encodings {
                    if ui
                        .selectable_value(&mut value.encoding, encoding, encoding.label())
                        .changed()
                    {
                        self.act = Some(Act::Edited);
                    }
                }
            });
    }

    fn key(
        &mut self,
        ui: &mut egui::Ui,
        param: Param,
        value: &mut Bytes,
        source: &KeySource,
        bytes: Option<usize>,
    ) {
        let palette = self.palette;
        self.row(ui, param.label(), bytes, |form, ui| {
            form.encoding(ui, param, value);
            form.secrets(ui);
            let (words, color) = match source {
                KeySource::Typed => {
                    let target = Target::Param(param);
                    form.recent(ui, target);
                    form.text(
                        ui,
                        target,
                        &mut value.text,
                        false,
                        "Typed keys are not saved",
                    );
                    return;
                }
                KeySource::Secret(name) => (name.as_str(), palette.text),
                KeySource::Locked => ("Click to unlock", palette.accent_text),
                KeySource::Gone => ("This secret is gone or has no text", palette.danger),
            };
            if controls::icon_button(ui, palette, Icon::Clear, "Type the key").clicked() {
                form.act = Some(Act::TypeKey);
            }
            let sense = if matches!(source, KeySource::Locked) {
                Sense::click()
            } else {
                Sense::hover()
            };
            let words = RichText::new(words).size(12.5).color(color);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                controls::icon(ui, Icon::Key, 13.0, palette.secondary);
                if ui.add(Label::new(words).truncate().sense(sense)).clicked() {
                    form.act = Some(Act::Unlock);
                }
            });
        });
    }

    /// The button that takes the key from Secrets.
    fn secrets(&mut self, ui: &mut egui::Ui) {
        let label = RichText::new("Secrets").size(12.0);
        if self.vault != VaultStatus::Unlocked {
            let button = egui::Button::new(label).min_size(vec2(0.0, 24.0));
            if ui
                .add(button)
                .on_hover_text("Unlock Secrets to use one as the key")
                .clicked()
            {
                self.act = Some(Act::Unlock);
            }
            return;
        }
        let keys = self.keys;
        ui.menu_button(label, |ui| {
            if keys.is_empty() {
                ui.label("No secrets with text yet");
            }
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for secret in keys {
                    if ui.button(secret.name.as_str()).clicked() {
                        self.act = Some(Act::PickKey(secret.id));
                        ui.close();
                    }
                }
            });
        });
    }

    /// The button that fills a field with a text from history.
    fn recent(&mut self, ui: &mut egui::Ui, target: Target) {
        let recent = self.recent;
        if recent.is_empty() {
            return;
        }
        ui.menu_button(RichText::new("\u{25BE}").size(12.0), |ui| {
            ui.set_max_width(280.0);
            ui.label(
                RichText::new("From history")
                    .size(11.0)
                    .color(self.palette.tertiary),
            );
            for entry in recent {
                let title = text::one_line(
                    text::plain(format::title(entry), 12.5, self.palette.text),
                    260.0,
                );
                if ui.button(title).clicked() {
                    self.act = Some(Act::Fill(target, entry.id));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Fill from history");
    }

    fn text(
        &mut self,
        ui: &mut egui::Ui,
        target: Target,
        value: &mut Zeroizing<String>,
        multiline: bool,
        hint: &str,
    ) {
        let palette = self.palette;
        let secret = matches!(target, Target::Param(param) if param.is_secret());
        let edit = if multiline {
            TextEdit::multiline(&mut **value).desired_rows(DATA_ROWS)
        } else {
            TextEdit::singleline(&mut **value).password(secret)
        };
        let id = match target {
            Target::Param(param) => egui::Id::unique(("pin-tool", salt(self.item), param.id())),
            Target::Variable(index) => egui::Id::unique(("pin-tool", salt(self.item), index)),
        };
        let edit = edit
            .id(id)
            .hint_text(RichText::new(hint).size(12.0).color(palette.tertiary))
            .font(FontId::monospace(12.0))
            .text_color(palette.text)
            .margin(vec2(8.0, 6.0));
        let width = ui.available_width();
        let response = if multiline {
            // A long text scrolls inside the field instead of pushing the settings away.
            let height = 15.0_f32.mul_add(3.0, 14.0);
            ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical()
                    .id_salt(id)
                    .max_height(height)
                    .show(ui, |ui| ui.add(edit.desired_width(f32::INFINITY)))
                    .inner
            })
            .inner
        } else {
            ui.add_sized(vec2(width, ROW_HEIGHT - 2.0), edit)
        };
        if !multiline {
            controls::focus_ring(ui, palette, &response);
        }
        if self.focus == Some(target) {
            response.request_focus();
        }
        if response.has_focus() {
            self.typing = if multiline {
                FormFocus::Lines
            } else {
                FormFocus::Field
            };
        }
        if response.changed() {
            self.act = Some(Act::Edited);
        }
    }

    fn result(&self, ui: &mut egui::Ui, open: &OpenTool) {
        let palette = self.palette;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new("Result").size(11.0).color(palette.tertiary));
            if let Some(note) = open.note {
                ui.label(RichText::new(note).size(11.0).color(palette.secondary));
            }
        });
        ui.add_space(5.0);
        well(ui, palette, |ui| {
            ScrollArea::vertical()
                .id_salt("pin-tool-result")
                .max_height(RESULT_HEIGHT - 24.0)
                .min_scrolled_height(RESULT_HEIGHT - 24.0)
                .auto_shrink(false)
                .show(ui, |ui| match &open.result {
                    Ok(value) => {
                        let mut job = LayoutJob::single_section(
                            start_of(value).to_owned(),
                            TextFormat::simple(FontId::monospace(12.5), palette.text),
                        );
                        job.wrap.break_anywhere = true;
                        // A selection copied with Cmd+C would skip the concealed copy and end up in
                        // history.
                        let selectable = !self.tool.reveals_secret();
                        ui.add(Label::new(job).wrap().selectable(selectable));
                    }
                    Err(err) => {
                        let color = if err.is_missing() {
                            palette.tertiary
                        } else {
                            palette.danger
                        };
                        ui.add(Label::new(problem(err, color)).wrap());
                    }
                });
        });
    }

    /// Asks for the name to save the settings under, in place of the result.
    fn naming(&mut self, ui: &mut egui::Ui, name: &mut String, focus: bool, replaces: bool) {
        let palette = self.palette;
        let label = if replaces {
            "Save Preset As \u{00B7} replaces the preset with this name"
        } else {
            "Save Preset As"
        };
        ui.label(RichText::new(label).size(11.0).color(palette.tertiary));
        ui.add_space(5.0);
        let response = ui
            .scope(|ui| {
                controls::field_look(ui, palette, palette.border);
                ui.add(
                    TextEdit::singleline(name)
                        .id_salt("pin-preset-name")
                        .hint_text(RichText::new("e.g. order id").color(palette.tertiary))
                        .font(FontId::proportional(14.0))
                        .text_color(palette.text)
                        .margin(vec2(10.0, 8.0))
                        .desired_width(f32::INFINITY),
                )
            })
            .inner;
        controls::focus_ring(ui, palette, &response);
        if focus {
            response.request_focus();
        }
        if response.has_focus() {
            self.typing = FormFocus::Field;
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new("Keeps the settings, namespace, template and which secret is the key.")
                .size(11.5)
                .color(palette.tertiary),
        );
    }
}

fn problem(err: &ToolError, color: Color32) -> RichText {
    RichText::new(err.to_string()).size(12.5).color(color)
}

/// The field to fill in next: the first one still needed, or else the first of all.
fn first_empty(form: &ToolForm) -> Option<Target> {
    let mut targets = Vec::new();
    for field in &form.fields {
        if let Value::Bytes(bytes) = &field.value
            && form.applies(field.param)
            && bytes.secret.is_none()
        {
            targets.push((Target::Param(field.param), bytes.text.is_empty()));
        }
        if field.param == Param::Data {
            let variables = form.variables.iter().enumerate();
            targets.extend(variables.map(|(i, v)| (Target::Variable(i), v.value.is_empty())));
        }
    }
    let empty = targets.iter().find(|(_, empty)| *empty);
    empty.or(targets.first()).map(|(target, _)| *target)
}

fn start_of(text: &str) -> &str {
    if text.len() <= SHOWN_RESULT {
        return text;
    }
    &text[..text.floor_char_boundary(SHOWN_RESULT)]
}

fn byte_count(bytes: usize) -> String {
    if bytes == 1 {
        "1 byte".to_owned()
    } else {
        format!("{bytes} bytes")
    }
}

/// Keeps widget state such as undo history apart between tools.
fn salt(item: ToolItem) -> String {
    format!("{item:?}")
}

fn icon(tool: Tool) -> Icon {
    match tool {
        Tool::UuidV5 | Tool::UuidV3 | Tool::UuidV4 | Tool::UuidV7 => Icon::Tool,
        Tool::Decrypt => Icon::Key,
        Tool::Encrypt => Icon::Lock,
        Tool::Hash => Icon::Code,
        Tool::Hmac => Icon::Shield,
        Tool::Convert => Icon::Text,
    }
}
