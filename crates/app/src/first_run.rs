//! First-run screen: pick or create a Workspace.

use std::path::{Path, PathBuf};

use gpui::{
    Context, Entity, EventEmitter, FontWeight, IntoElement, PathPromptOptions, Render, Window, div,
    img, prelude::*, px,
};
use gpui_component::ActiveTheme;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use kiln_core::validate::check_workspace_name;
use kiln_core::{Workspace, validate_prefix};

use crate::motion::{staged, wipe_in};
use crate::tokens::{radius, space, text};
use crate::ui::{error_text, field, paint_probe, screen, value_box};

/// Emitted once a Workspace was opened or initialised.
pub struct Opened(pub Workspace);

impl EventEmitter<Opened> for FirstRunView {}

enum Step {
    Choose,
    /// A folder without `.kiln/`: offer to make it a Workspace.
    Convert(PathBuf),
    Create(Option<PathBuf>),
}

type Then = fn(&mut FirstRunView, PathBuf, &mut Window, &mut Context<FirstRunView>);

pub struct FirstRunView {
    step: Step,
    /// Set once the system folder picker failed: the path is typed instead.
    typed: Option<Then>,
    path: Entity<InputState>,
    error: Option<String>,
    prefix: Entity<InputState>,
    name: Entity<InputState>,
}

impl FirstRunView {
    pub fn new(
        default_prefix: &str,
        notice: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefix = default_prefix.to_string();
        Self {
            step: Step::Choose,
            typed: None,
            path: cx.new(|cx| InputState::new(window, cx).placeholder("Folder path")),
            error: notice,
            prefix: cx.new(|cx| InputState::new(window, cx).default_value(prefix)),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Workspace folder name")),
        }
    }

    pub fn set_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message);
        cx.notify();
    }

    fn pick_folder(
        &mut self,
        prompt: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        self.typed = None;
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| then(this, path, window, cx));
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.typed = Some(then);
                    let message = format!("No folder picker, type the path instead. ({e:#})");
                    this.set_error(message, cx);
                });
            }
            Err(_) => {}
        })
        .detach();
    }

    fn use_typed(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.path.read(cx).value().trim().to_string();
        let path = match (typed.strip_prefix("~/"), std::env::home_dir()) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(&typed),
        };
        if path.is_dir() {
            self.typed = None;
            self.error = None;
            then(self, path, window, cx);
        } else {
            self.error = Some(format!("\"{typed}\" is not a folder"));
        }
        cx.notify();
    }

    fn open_existing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder("Open Workspace", window, cx, |this, path, _, cx| {
            this.picked_existing(&path, cx);
        });
    }

    /// A folder was chosen to open: a Workspace opens, any other folder offers conversion.
    pub fn picked_existing(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.error = None;
        if Workspace::has_marker(path) {
            match Workspace::open(path) {
                Ok(ws) => cx.emit(Opened(ws)),
                Err(e) => self.error = Some(e.to_string()),
            }
        } else if path.is_dir() {
            self.step = Step::Convert(path.to_path_buf());
        } else {
            self.error = Some(format!("{} is not a folder", path.display()));
        }
        cx.notify();
    }

    fn make_workspace(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let prefix = self.prefix.read(cx).value().trim().to_string();
        self.init_at(&folder, &prefix, cx);
    }

    fn init_at(&mut self, folder: &Path, prefix: &str, cx: &mut Context<Self>) {
        self.error = None;
        if validate_prefix(prefix).is_err() {
            self.error =
                Some("ID prefix: use ASCII letters and digits, starting with a letter".into());
        } else {
            match Workspace::init(folder, prefix) {
                Ok(ws) => cx.emit(Opened(ws)),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        cx.notify();
    }

    fn create_new(&mut self, parent: Option<PathBuf>, cx: &mut Context<Self>) {
        self.error = None;
        let name = self.name.read(cx).value().trim().to_string();
        let prefix = self.prefix.read(cx).value().trim().to_string();
        let Some(parent) = parent else {
            self.error = Some("Choose a parent folder first".into());
            cx.notify();
            return;
        };
        if let Err(e) = check_workspace_name(&name) {
            self.error = Some(e.message);
            cx.notify();
            return;
        }
        let target = parent.join(&name);
        if target.exists() {
            self.error = Some(format!(
                "{} already exists. Use \"Open existing Workspace\" for existing folders.",
                target.display()
            ));
            cx.notify();
            return;
        }
        self.init_at(&target, &prefix, cx);
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.step = Step::Choose;
        self.typed = None;
        self.error = None;
        cx.notify();
    }

    fn prefix_field(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        field(
            "ID prefix",
            Input::new(&self.prefix),
            Some("Ticket IDs look like kiln-12. Stored in the Workspace's .kiln/config.toml."),
            None,
            cx,
        )
    }
}

impl Render for FirstRunView {
    /// At `.child(staged`: The primary action leads; the other follows.
    ///
    /// At `.child(wipe_in`: Each step is uncovered in place.
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = div()
            .w(px(520.0))
            .flex()
            .flex_col()
            .gap(space::MD)
            .p(space::XL)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(radius::LG)
            .bg(cx.theme().popover)
            .child(img(crate::assets::LOGO).size(px(56.0)))
            .child(
                div()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Welcome to Kiln"),
            );

        match &self.step {
            Step::Choose => {
                card = card
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "A Workspace is a folder of markdown files that Kiln manages \
                                 Tickets in. Open one, or create a new one.",
                            ),
                    )
                    .child(
                        Button::new("open-existing")
                            .primary()
                            .label("Open existing Workspace\u{2026}")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_existing(window, cx);
                            })),
                    )
                    .child(staged(
                        div().flex().flex_col().child(
                            Button::new("create-new")
                                .ghost()
                                .label("Create new Workspace\u{2026}")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step = Step::Create(None);
                                    this.typed = None;
                                    this.error = None;
                                    cx.notify();
                                })),
                        ),
                        "first-run-secondary",
                        2,
                    ));
            }
            Step::Convert(folder) => {
                let folder = folder.clone();
                card = card
                    .child(value_box(folder.display().to_string(), cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "This folder is not a Kiln Workspace yet. Making it one adds \
                                 a .kiln folder and a few empty folders; your existing files \
                                 are left untouched.",
                            ),
                    )
                    .child(self.prefix_field(cx))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("make-workspace")
                                    .primary()
                                    .label("Make this a Workspace")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.make_workspace(folder.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("back")
                                    .ghost()
                                    .label("Back")
                                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                            ),
                    );
            }
            Step::Create(parent) => {
                let parent_label = parent
                    .as_ref()
                    .map_or("No folder chosen".to_string(), |p| p.display().to_string());
                let parent = parent.clone();
                card = card
                    .child(field(
                        "Parent folder",
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_1().child(value_box(parent_label, cx)))
                            .child(
                                Button::new("choose-parent")
                                    .label("Choose\u{2026}")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_folder(
                                            "Choose parent folder",
                                            window,
                                            cx,
                                            |this, path, _, cx| {
                                                this.step = Step::Create(Some(path));
                                                cx.notify();
                                            },
                                        );
                                    })),
                            ),
                        None,
                        None,
                        cx,
                    ))
                    .child(field("Folder name", Input::new(&self.name), None, None, cx))
                    .child(self.prefix_field(cx))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("create")
                                    .primary()
                                    .label("Create Workspace")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.create_new(parent.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("back")
                                    .ghost()
                                    .label("Back")
                                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                            ),
                    );
            }
        }
        if let Some(then) = self.typed {
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.path)))
                    .child(Button::new("use-path").label("Use path").on_click(
                        cx.listener(move |this, _, window, cx| this.use_typed(then, window, cx)),
                    )),
            );
        }
        if let Some(e) = &self.error {
            card = card.child(error_text(e, cx));
        }
        screen(cx)
            .items_center()
            .justify_center()
            .child(wipe_in(
                match self.step {
                    Step::Choose => "first-run-choose",
                    Step::Convert(_) => "first-run-convert",
                    Step::Create(_) => "first-run-create",
                },
                card,
            ))
            .child(paint_probe("first-run"))
    }
}
