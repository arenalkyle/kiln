//! The command of Claude Sessions and what applies to them.

use std::path::{Path, PathBuf};

use gpui::{
    Context, Div, Entity, HighlightStyle, PathPromptOptions, SharedString, StyledText, Window, div,
    prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Disableable};
use kiln_core::Settings;
use kiln_core::accounts;
use kiln_core::git::repo_info;
use kiln_core::kit::{AgentUse, KitFor, Whose, agents_in_use};
use kiln_core::primer::comment_repos_left_out;
use kiln_core::validate::MAX_NO_COMMENT_REPOS;

use crate::settings_view::registry::{Control, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::terminal_area::TerminalArea;
use crate::tokens::space;
use crate::ui::{error_text, value_box};

/// The settings key of the no-code-comments list, and of its error.
pub(in crate::settings_view) const REPOS: &str = "no_comment_repos";

/// The main checkout of the repository holding `folder`, or why there is none.
fn main_checkout_of(folder: &Path) -> Result<PathBuf, String> {
    match repo_info(folder) {
        Ok(Some(info)) => Ok(info.main_checkout()),
        Ok(None) => Err(format!(
            "{} is not inside a git repository",
            folder.display()
        )),
        Err(e) => Err(format!("Could not ask git: {e}")),
    }
}

fn agent_line(agent: &AgentUse) -> (String, usize) {
    let whose = match agent.whose {
        Whose::Yours => "yours",
        Whose::Project => "this project's",
        Whose::Kiln => "Kiln's",
    };
    let mut line = format!("{}: {whose} ", agent.name);
    let path_at = line.len();
    match &agent.path {
        Some(path) => line.push_str(&path.display().to_string()),
        None => line.push_str("built in"),
    }
    (line, path_at)
}

pub(in crate::settings_view) struct State {
    pub(in crate::settings_view) agent: Entity<InputState>,
    pub(in crate::settings_view) browser_command: Entity<InputState>,
    claude_scrollback: bool,
    claude_folding: bool,
    no_comment_repos: Vec<PathBuf>,
    /// Folders still being looked up in git; saving waits for them.
    pub(in crate::settings_view) checking_repos: usize,
    agents_in_use: Option<(PathBuf, Vec<AgentUse>)>,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let agent_value = s.agent_command.clone();
        let browser_value = s.playwright_mcp_command.clone();
        Self {
            agent: cx.new(|cx| InputState::new(window, cx).default_value(agent_value)),
            browser_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(browser_value)
                    .placeholder("Off")
            }),
            claude_scrollback: s.claude_scrollback,
            claude_folding: s.claude_folding,
            no_comment_repos: s.no_comment_repos.clone(),
            checking_repos: 0,
            agents_in_use: None,
        }
    }
}

impl SettingsView {
    pub(in crate::settings_view) fn find_agents(
        &mut self,
        area: &Entity<TerminalArea>,
        cx: &mut Context<Self>,
    ) {
        let area = area.read(cx);
        let Some(root) = area.workspace().map(|ws| ws.root().to_path_buf()) else {
            return;
        };
        let session = area.focused_tab().and_then(|t| area.session_in(t.terminal));
        let cwd = session.map_or_else(|| root.clone(), |s| PathBuf::from(&s.cwd));
        let account = session.and_then(|s| s.account.as_deref());
        let own = account.and_then(|id| {
            let account = self.settings.accounts.iter().find(|a| a.id == id)?;
            accounts::folder(&self.dirs, account).ok()
        });
        let claude_dir = own.or_else(|| self.first_account().map(|first| first.dir));
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let folder = cwd.clone();
        let found = cx.background_spawn(async move {
            agents_in_use(&KitFor {
                root: &root,
                workspace: "",
                claude_dir: claude_dir.as_deref(),
                cwd: &cwd,
                home: home.as_deref().map(Path::new),
            })
        });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.claude.agents_in_use = Some((folder, found));
                cx.notify();
            });
        })
        .detach();
    }

    fn agents_list(&self, cx: &mut Context<Self>) -> Div {
        let list = div().flex().flex_col().gap(space::XS).min_w_0();
        let Some((folder, agents)) = &self.claude.agents_in_use else {
            return list;
        };
        let muted = HighlightStyle {
            color: Some(cx.theme().muted_foreground),
            ..Default::default()
        };
        list.child(div().child(format!("In {}", folder.display())))
            .children(agents.iter().map(|agent| {
                let (line, path_at) = agent_line(agent);
                let end = line.len();
                div().child(StyledText::new(line).with_highlights([(path_at..end, muted)]))
            }))
    }

    pub fn set_claude_scrollback(&mut self, on: bool, cx: &mut Context<Self>) {
        self.claude.claude_scrollback = on;
        cx.notify();
    }

    pub fn set_claude_folding(&mut self, on: bool, cx: &mut Context<Self>) {
        self.claude.claude_folding = on;
        cx.notify();
    }

    pub fn set_agent_command(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.to_string();
        self.claude
            .agent
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    fn pick_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add repository".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.add_repo(path, cx));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.repo_error(format!(
                        "No folder picker; install xdg-desktop-portal-gtk. ({e:#})"
                    ));
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    /// Lists the main checkout of the repository holding `folder`, asking git off the UI thread.
    pub fn add_repo(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.errors.remove(REPOS);
        self.claude.checking_repos += 1;
        let lookup = cx.background_spawn(async move { main_checkout_of(&folder) });
        cx.spawn(async move |this, cx| {
            let found = lookup.await;
            let _ = this.update(cx, |this, cx| {
                this.claude.checking_repos -= 1;
                match found {
                    Ok(repo) => this.list_repo(repo),
                    Err(reason) => this.repo_error(reason),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list_repo(&mut self, repo: PathBuf) {
        if self.claude.no_comment_repos.contains(&repo) {
            self.repo_error(format!("{} is already listed", repo.display()));
        } else if self.claude.no_comment_repos.len() >= MAX_NO_COMMENT_REPOS {
            self.repo_error(format!("At most {MAX_NO_COMMENT_REPOS} repositories"));
        } else {
            self.claude.no_comment_repos.push(repo);
        }
    }

    fn repo_error(&mut self, message: String) {
        self.errors.insert(REPOS.into(), message);
    }

    pub fn remove_repo(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.claude.no_comment_repos.len() {
            self.claude.no_comment_repos.remove(i);
        }
        self.errors.remove(REPOS);
        cx.notify();
    }

    #[cfg(test)]
    pub fn agent_lines(&self) -> Vec<String> {
        let found = self
            .claude
            .agents_in_use
            .iter()
            .flat_map(|(_, agents)| agents);
        found.map(|agent| agent_line(agent).0).collect()
    }

    #[cfg(test)]
    pub fn repos(&self) -> (&[PathBuf], Option<&str>, bool) {
        (
            &self.claude.no_comment_repos,
            self.err(REPOS),
            self.claude.checking_repos == 0,
        )
    }

    fn repos_list(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_2();
        for (i, repo) in self.claude.no_comment_repos.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(value_box(repo.display().to_string(), cx)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("remove-repo-{i}")))
                            .ghost()
                            .ml(space::DESTRUCTIVE)
                            .label("Remove")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.keep_row_focus(REPOS, window, cx);
                                this.remove_repo(i, cx);
                            })),
                    ),
            );
        }
        let left_out = comment_repos_left_out(&self.claude.no_comment_repos);
        if left_out > 0 {
            list = list.child(error_text(
                &format!(
                    "These paths are too long to tell agents all of them: the last {left_out} \
                     would only be counted. List fewer repositories."
                ),
                cx,
            ));
        }
        list = list.child(
            div().child(
                Button::new("add-repo")
                    .label("Add repository\u{2026}")
                    .disabled(self.claude.checking_repos > 0)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_repo(window, cx))),
            ),
        );
        list
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Claude",
    rows: &[
        Setting {
            key: "agent_command",
            name: "Agent command",
            description: "Command Kiln runs in a terminal for each Session. Applies to Sessions \
                          started from now on.",
            default: "claude",
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Input::new(&view.claude.agent)),
                store: |view, s, _, cx| {
                    s.agent_command = view.claude.agent.read(cx).value().trim().to_string();
                },
                reset: Some(|view, s, window, cx| {
                    view.set_agent_command(&s.agent_command, window, cx);
                }),
            }),
        },
        Setting {
            key: "claude_scrollback",
            name: "Keep Claude's conversation in the terminal's scrollback",
            description: "Starts Claude Code with its classic renderer, so the scrollbar works. \
                          Applies to terminals opened from now on.",
            default: "On",
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.claude.claude_scrollback,
                        true,
                        cx,
                        SettingsView::set_claude_scrollback,
                    )
                },
                store: |view, s, _, _| s.claude_scrollback = view.claude.claude_scrollback,
                reset: Some(|view, s, _, cx| view.set_claude_scrollback(s.claude_scrollback, cx)),
            }),
        },
        Setting {
            key: "claude_folding",
            name: "Full output with folding",
            description: "Claude Code prints commands, output and messages in full, and Kiln \
                          folds them; a click opens one. Applies to Sessions started from now on.",
            default: "Off",
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.claude.claude_folding,
                        true,
                        cx,
                        SettingsView::set_claude_folding,
                    )
                },
                store: |view, s, _, _| s.claude_folding = view.claude.claude_folding,
                reset: Some(|view, s, _, cx| view.set_claude_folding(s.claude_folding, cx)),
            }),
        },
        Setting {
            key: REPOS,
            name: "No code comments",
            description: "Agents are told not to write code comments there. Nothing is removed \
                          from existing code. Applies to Sessions started from now on.",
            default: "No repositories",
            control: Some(Control {
                labelled: false,
                draw: |view, _, cx| view.repos_list(cx),
                store: |view, s, _, _| s.no_comment_repos = view.claude.no_comment_repos.clone(),
                reset: Some(|view, s, _, cx| {
                    view.claude.no_comment_repos = s.no_comment_repos.clone();
                    view.errors.remove(REPOS);
                    cx.notify();
                }),
            }),
        },
        Setting {
            key: "playwright_mcp_command",
            name: "Browser tool command",
            description: "Command that starts the Playwright MCP server, so a Claude Session gets \
                          a browser, e.g. npx @playwright/mcp@latest. Blank is off.",
            default: "Off",
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Input::new(&view.claude.browser_command)),
                store: |view, s, _, cx| {
                    s.playwright_mcp_command = view
                        .claude
                        .browser_command
                        .read(cx)
                        .value()
                        .trim()
                        .to_string();
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.playwright_mcp_command.clone();
                    view.claude
                        .browser_command
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "agents",
            name: "Agents",
            description: "Whose finder, runner, builder and reviewer a Session and a Ghost use. \
                          Your own of the same name wins.",
            default: "Kiln's",
            control: Some(Control {
                labelled: false,
                draw: |view, _, cx| view.agents_list(cx),
                store: |_, _, _, _| {},
                reset: None,
            }),
        },
    ],
};
