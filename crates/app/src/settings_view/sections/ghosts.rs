//! Ghosts: the switch and its limits, and what they may do in each repository.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Context, Div, Entity, PathPromptOptions, SharedString, Window, div,
    prelude::*, px,
};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme as _, Selectable as _};
use kiln_core::Settings;
use kiln_core::ghost::merge::{Rule, add_rule, rule_on_base, sentence};
use kiln_core::settings::{
    GHOSTS_MAX_RUNNING_RANGE, GHOSTS_STOP_AT_PERCENT_RANGE, MergeMethod, MergeRule, Repo,
};

use crate::settings_view::registry::{Control, Errors, Part, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::tokens::{HIT_TARGET, space, text};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Ghosts",
    rows: &[
        Setting {
            key: "ghosts",
            name: "Ghosts",
            description: "Sessions that work without a terminal: whether they run, how many at \
                          once, and the share of the 5-hour limit past which none starts.",
            default: "Off",
            changes: Part::Text,
            control: Some(Control {
                labelled: true,
                draw: draw_switch,
                store: save_switch,
                reset: Some(|view, s, window, cx| view.ghosts.show(s, window, cx)),
            }),
        },
        Setting {
            key: "repos",
            name: "Repositories",
            description: "What Kiln may do with the pull requests of each repository, and the \
                          connectors a Ghost may use there.",
            default: "None",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_repos,
                store: save_repos,
                reset: None,
            }),
        },
        Setting {
            key: "tree_pages",
            name: "Page per finished tree",
            description: "Writes an HTML page into the Workspace when a Ghost tree finishes.",
            default: "Off",
            changes: Part::Text,
            control: Some(Control {
                labelled: true,
                draw: draw_tree_pages,
                store: save_tree_pages,
                reset: Some(|view, s, _, cx| {
                    view.ghosts.tree_pages = s.tree_pages;
                    cx.notify();
                }),
            }),
        },
    ],
};

struct RepoRow {
    /// As loaded, with what the page does not show.
    repo: Repo,
    name: Entity<InputState>,
    connectors: Entity<InputState>,
}

pub(in crate::settings_view) struct State {
    pub(in crate::settings_view) on: bool,
    tree_pages: bool,
    max_running: Entity<InputState>,
    stop_at: Entity<InputState>,
    repos: Vec<RepoRow>,
    /// The default branch and its sentence, by repository folder, once read.
    rules: BTreeMap<PathBuf, Result<(String, Rule), String>>,
}

fn input(value: String, window: &mut Window, cx: &mut Context<SettingsView>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
    input
}

fn repo_row(repo: Repo, window: &mut Window, cx: &mut Context<SettingsView>) -> RepoRow {
    RepoRow {
        name: input(repo.name.clone(), window, cx),
        connectors: input(repo.mcp_servers.join(", "), window, cx),
        repo,
    }
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            on: s.ghosts.on,
            tree_pages: s.tree_pages,
            max_running: input(s.ghosts.max_running.to_string(), window, cx),
            stop_at: input(s.ghosts.stop_at_percent.to_string(), window, cx),
            repos: s
                .repos
                .iter()
                .map(|r| repo_row(r.clone(), window, cx))
                .collect(),
            rules: BTreeMap::new(),
        }
    }

    fn show(&mut self, s: &Settings, window: &mut Window, cx: &mut Context<SettingsView>) {
        self.on = s.ghosts.on;
        for (input, value) in [
            (&self.max_running, s.ghosts.max_running),
            (&self.stop_at, s.ghosts.stop_at_percent),
        ] {
            input.update(cx, |i, cx| i.set_value(value.to_string(), window, cx));
        }
        cx.notify();
    }
}

impl SettingsView {
    /// Reads, off the UI thread, whether the repositories Kiln may merge in have the sentence.
    pub(in crate::settings_view) fn watch_ghost_rules(&self, cx: &mut Context<Self>) {
        for row in &self.ghosts.repos {
            if row.repo.merge == MergeRule::WhenGreen {
                self.read_ghost_rule(row.repo.path.clone(), None, cx);
            }
        }
    }

    /// With `add`, writes the sentence for that branch first.
    fn read_ghost_rule(&self, repo: PathBuf, add: Option<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let path = repo.clone();
            let read = cx
                .background_executor()
                .spawn(async move {
                    if let Some(base) = add {
                        add_rule(&path, &base)?;
                    }
                    rule_on_base(&path)
                })
                .await
                .map_err(|e| e.to_string());
            let _ = this.update(cx, |this, cx| {
                this.ghosts.rules.insert(repo, read);
                cx.notify();
            });
        })
        .detach();
    }

    fn add_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add repository".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.ghosts.repos.iter().any(|r| r.repo.path == path) {
                        return;
                    }
                    let repo = Repo {
                        name: folder_name(&path),
                        path,
                        ..Repo::default()
                    };
                    let row = repo_row(repo, window, cx);
                    this.ghosts.repos.push(row);
                    cx.notify();
                });
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.errors.insert(
                        "repos".into(),
                        format!("No folder picker; install xdg-desktop-portal-gtk. ({e:#})"),
                    );
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }
}

fn folder_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn save_switch(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
    let state = &view.ghosts;
    s.ghosts.on = state.on;
    let number = |input: &Entity<InputState>| input.read(cx).value().trim().parse::<u32>().ok();
    match number(&state.max_running).filter(|n| GHOSTS_MAX_RUNNING_RANGE.contains(n)) {
        Some(n) => s.ghosts.max_running = n,
        None => {
            errors.insert("ghosts".into(), "At once: enter 1 to 8".into());
        }
    }
    match number(&state.stop_at).filter(|n| GHOSTS_STOP_AT_PERCENT_RANGE.contains(n)) {
        Some(n) => s.ghosts.stop_at_percent = n,
        None => {
            errors.insert("ghosts".into(), "5-hour limit: enter 1 to 100".into());
        }
    }
}

fn save_tree_pages(view: &SettingsView, s: &mut Settings, _: &mut Errors, _: &App) {
    s.tree_pages = view.ghosts.tree_pages;
}

fn draw_tree_pages(view: &SettingsView, row: &Setting, cx: &mut Context<SettingsView>) -> Div {
    switch(row, view.ghosts.tree_pages, true, cx, |this, on, cx| {
        this.ghosts.tree_pages = on;
        cx.notify();
    })
}

fn save_repos(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
    let repos: Vec<Repo> = view
        .ghosts
        .repos
        .iter()
        .map(|row| {
            let mut repo = row.repo.clone();
            repo.name = row.name.read(cx).value().trim().to_owned();
            repo.mcp_servers = row
                .connectors
                .read(cx)
                .value()
                .split(',')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .map(str::to_owned)
                .collect();
            repo
        })
        .collect();
    let unnamed = repos
        .iter()
        .enumerate()
        .any(|(i, r)| r.name.is_empty() || repos[..i].iter().any(|other| other.name == r.name));
    if unnamed {
        errors.insert(
            "repos".into(),
            "Give each repository a name of its own".into(),
        );
    }
    s.repos = repos;
}

fn draw_switch(view: &SettingsView, row: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let state = &view.ghosts;
    let field = |input: &Entity<InputState>, label: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(space::SM)
            .child(div().w(px(80.0)).child(Input::new(input)))
            .child(div().text_size(text::SMALL).child(label))
    };
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(switch(row, state.on, true, cx, |this, on, cx| {
            this.ghosts.on = on;
            cx.notify();
        }))
        .child(field(&state.max_running, "at once, 1 to 8"))
        .child(field(
            &state.stop_at,
            "percent of the 5-hour limit: past it none starts",
        ))
}

fn choice(
    id: String,
    label: &'static str,
    on: bool,
    cx: &mut Context<SettingsView>,
    set: impl Fn(&mut SettingsView, &mut Context<SettingsView>) + 'static,
) -> Button {
    Button::new(SharedString::from(id))
        .label(label)
        .h(HIT_TARGET)
        .selected(on)
        .on_click(cx.listener(move |this, _, _, cx| {
            set(this, cx);
            cx.notify();
        }))
}

fn draw_rule(view: &SettingsView, i: usize, cx: &mut Context<SettingsView>) -> Div {
    let path = view.ghosts.repos[i].repo.path.clone();
    let muted = cx.theme().muted_foreground;
    let note = |words: String| {
        div()
            .text_size(text::SMALL)
            .text_color(muted)
            .child(SharedString::from(words))
    };
    let box_ = div().flex().flex_col().gap(space::XS);
    let (base, rule) = match view.ghosts.rules.get(&path) {
        None => return box_.child(note("Reading the base branch…".to_owned())),
        Some(Err(e)) => return box_.child(note(format!("Cannot read the base branch: {e}"))),
        Some(Ok((base, rule))) => (base.clone(), *rule),
    };
    if rule == Rule::NotNeeded {
        return box_.child(note(format!("Kiln may merge into {base} as it is.")));
    }
    let status = match rule {
        Rule::OnBase => format!("{base} has it."),
        Rule::OnlyHere => {
            format!("Your checkout has it, {base} does not yet: commit it and bring it to {base}.")
        }
        _ => format!("{base} does not have it."),
    };
    let line = sentence(&base);
    let add = (rule == Rule::Missing).then(|| {
        div().child(
            Button::new(SharedString::from(format!("ghost-rule-{i}")))
                .label("Add it")
                .h(HIT_TARGET)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.read_ghost_rule(path.clone(), Some(base.clone()), cx);
                })),
        )
    });
    box_.child(note("The project's CLAUDE.md needs this line:".to_owned()))
        .child(div().text_size(text::SMALL).child(line))
        .child(note(status))
        .children(add)
}

fn draw_repo(view: &SettingsView, i: usize, cx: &mut Context<SettingsView>) -> Div {
    let row = &view.ghosts.repos[i];
    let repo = &row.repo;
    let merges = repo.merge == MergeRule::WhenGreen;
    let squash = repo.method == MergeMethod::Squash;
    let stops = choice(
        format!("ghost-stop-pr-{i}"),
        "Stop at the pull request",
        repo.merge == MergeRule::Stop,
        cx,
        move |this, _| this.ghosts.repos[i].repo.merge = MergeRule::Stop,
    );
    let green = choice(
        format!("ghost-green-{i}"),
        "Merge when CI passes and the review is clean",
        merges,
        cx,
        move |this, cx| {
            let repo = &mut this.ghosts.repos[i].repo;
            repo.merge = MergeRule::WhenGreen;
            let path = repo.path.clone();
            this.read_ghost_rule(path, None, cx);
        },
    );
    let commit = choice(
        format!("ghost-merge-commit-{i}"),
        "Merge commit",
        repo.method == MergeMethod::Merge,
        cx,
        move |this, _| this.ghosts.repos[i].repo.method = MergeMethod::Merge,
    );
    let squashed = choice(
        format!("ghost-squash-{i}"),
        "Squash",
        squash,
        cx,
        move |this, _| this.ghosts.repos[i].repo.method = MergeMethod::Squash,
    );
    let one = Checkbox::new(SharedString::from(format!("ghost-one-pr-{i}")))
        .min_h(HIT_TARGET)
        .py(space::XS)
        .label("One pull request only")
        .checked(repo.one_pr)
        .on_click(cx.listener(move |this, on: &bool, _, cx| {
            this.ghosts.repos[i].repo.one_pr = *on;
            cx.notify();
        }));
    let remove = Button::new(SharedString::from(format!("ghost-remove-{i}")))
        .label("Remove")
        .h(HIT_TARGET)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.ghosts.repos.remove(i);
            cx.notify();
        }));
    let line = || div().flex().flex_wrap().items_center().gap(space::SM);
    let small = |words: String| {
        div()
            .text_size(text::SMALL)
            .child(SharedString::from(words))
    };
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .py(space::SM)
        .child(small(repo.path.display().to_string()))
        .child(
            line()
                .child(div().w(px(200.0)).max_w_full().child(Input::new(&row.name)))
                .child(remove),
        )
        .child(line().child(stops).child(green))
        .children(merges.then(|| draw_rule(view, i, cx)))
        .child(line().child(commit).child(squashed))
        .child(one)
        .child(small(
            "Connectors it may use, separated by commas".to_owned(),
        ))
        .child(Input::new(&row.connectors))
}

fn draw_repos(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let rows: Vec<Div> = (0..view.ghosts.repos.len())
        .map(|i| draw_repo(view, i, cx))
        .collect();
    div().flex().flex_col().children(rows).child(
        div().child(
            Button::new("ghost-add-repository")
                .label("Add a repository…")
                .h(HIT_TARGET)
                .on_click(cx.listener(|this, _, window, cx| this.add_repository(window, cx))),
        ),
    )
}
