//! The usage table (P4.3.2): tokens, efficiency and cost per model and per Session, for today,
//! the 5-hour window and the last 7 days. It grows out of the status bar, which owns it
//! ([`crate::ticker`]); one panel at a time, so the card panel closes for it and it for that.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, IntoElement, MouseDownEvent, Pixels, Point, Render,
    SharedString, Task, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme, Theme};
use kiln_core::accounts::AccountName;
use kiln_core::index::Index;
use kiln_core::savings::{self, HINT, NOT_ENOUGH, Pair, Report, Spend};
use kiln_core::settings::{Account, Settings};
use kiln_core::usage::{
    ModelCost, Periods, Tokens, UNKNOWN_MODEL, UsageReport, format_cost, format_tokens,
};
use kiln_core::usage_groups::GroupUse;
use kiln_core::windows::WindowId;
use kiln_core::workspace::Workspace;
use kiln_core::{Dirs, Result};

use crate::accounts_model::colour;
use crate::cards_panel::ClosePanel;
use crate::start_box::account_label;
use crate::status_bar_model::{percent_of, short_model};
use crate::terminal_area::TerminalArea;
use crate::tokens::{radius, space, text};

pub const USAGE_WIDTH: f32 = 520.0;
/// Width of one column of figures.
const CELL: f32 = 72.0;
pub const COLUMNS: [&str; 5] = ["in", "out", "cache read", "efficiency", "cost (about)"];
const NONE: &str = "\u{2013}";
/// The part that compares what was used before and after each marked change (56.2).
const CHANGES: &str = "Changes";
/// Its columns: what was new context stands where the input does.
const CHANGE_COLUMNS: [&str; 5] = ["stored", "out", "re-read", "", "cost (about)"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    title: &'static str,
    empty: &'static str,
    rows: Vec<GroupRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GroupRow {
    label: String,
    cells: [String; 4],
}

fn group_of(title: &'static str, empty: &'static str, _uses: Vec<GroupUse>) -> Group {
    Group {
        title,
        empty,
        rows: Vec::new(),
    }
}

fn load_groups(
    _ws: &Workspace,
    _dirs: &Dirs,
    _report: &UsageReport,
) -> std::result::Result<[Group; 2], String> {
    Ok([group_of("", "", Vec::new()), group_of("", "", Vec::new())])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    /// A Session's cost, on a line under its name: beside it there is no room.
    pub note: Option<String>,
    /// A model of the Session above it.
    pub indent: bool,
    pub cells: [String; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The account's name and colour name, on the first section of its part.
    pub account: Option<(String, Option<String>)>,
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// The table with a part per account, headed by its name: the first account's, then the `further`
/// ones of Settings, then any removed since. One account looks as it did without parts.
pub fn by_account(
    report: &UsageReport,
    names: &[AccountName],
    further: &[Account],
    name: impl Fn(&str) -> Option<u32>,
) -> Vec<Section> {
    let mut ids: Vec<Option<&str>> = vec![None];
    ids.extend(further.iter().map(|a| Some(a.id.as_str())));
    for id in report.accounts.keys().map(Option::as_deref) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let parts: Vec<(Option<&str>, Vec<Section>)> = ids
        .into_iter()
        .map(|id| (id, table(&report.of(id), &name)))
        .filter(|(_, sections)| !sections.is_empty())
        .collect();
    let headed = !further.is_empty() || parts.iter().any(|(id, _)| id.is_some());
    parts
        .into_iter()
        .flat_map(|(id, mut sections)| {
            if headed && let Some(first) = sections.first_mut() {
                first.account = Some(account_label(names, further, id));
            }
            sections
        })
        .collect()
}

type Pick = fn(&Periods) -> Tokens;
type PickCost = fn(&ModelCost) -> u64;

fn row(label: String, indent: bool, tokens: &Tokens, cost: Option<u64>) -> Row {
    Row {
        label,
        note: None,
        indent,
        cells: [
            format_tokens(tokens.input_all()),
            format_tokens(tokens.output),
            format_tokens(tokens.cache_read),
            percent_of(tokens).unwrap_or_else(|| NONE.to_owned()),
            cost.filter(|c| *c > 0)
                .map_or_else(|| NONE.to_owned(), format_cost),
        ],
    }
}

/// Models with use or cost in the period, most tokens first.
fn model_rows(
    models: &BTreeMap<String, Periods>,
    costs: Option<&BTreeMap<String, ModelCost>>,
    pick: Pick,
    pick_cost: PickCost,
    indent: bool,
) -> Vec<Row> {
    let cost = |id: &str| costs.and_then(|c| c.get(id)).map_or(0, pick_cost);
    let mut ids: Vec<&str> = models.keys().map(String::as_str).collect();
    if let Some(costs) = costs {
        ids.extend(
            costs
                .keys()
                .map(String::as_str)
                .filter(|id| !models.contains_key(*id)),
        );
    }
    let mut found: Vec<(&str, Tokens)> = ids
        .into_iter()
        .map(|id| (id, models.get(id).map(pick).unwrap_or_default()))
        .filter(|(id, tokens)| tokens.total() > 0 || cost(id) > 0)
        .collect();
    found.sort_by(|a, b| b.1.total().cmp(&a.1.total()).then(a.0.cmp(b.0)));
    found
        .into_iter()
        .map(|(id, tokens)| {
            let name = if id == UNKNOWN_MODEL {
                "Unknown model".to_owned()
            } else {
                short_model(id)
            };
            row(name, indent, &tokens, costs.map(|_| cost(id)))
        })
        .collect()
}

/// The table: for each period with anything in it, a row per model and then a row per Session
/// with its models. `name` is a Session's number in the bar; without one, the end of its ID names
/// it.
///
/// At `let status = report.statuses.get(&s.session);`: Claude Code reports a Session's cost as one
/// total, not by period.
pub fn table(report: &UsageReport, name: impl Fn(&str) -> Option<u32>) -> Vec<Section> {
    let periods: [(&str, Pick, PickCost); 3] = [
        ("Today", |p| p.today, |c| c.today),
        ("5-hour window", |p| p.window, |c| c.window),
        ("7 days", |p| p.week, |c| c.week),
    ];
    periods
        .into_iter()
        .filter_map(|(title, pick, pick_cost)| {
            let mut rows = model_rows(
                &report.models,
                Some(&report.model_costs),
                pick,
                pick_cost,
                false,
            );
            let mut sessions: Vec<(String, Option<String>, &_)> = report
                .sessions
                .iter()
                .filter(|s| pick(&s.periods).total() > 0)
                .map(|s| {
                    let label = match name(&s.session) {
                        Some(n) => format!("Session {n}"),
                        None => format!("Session {}", kiln_core::session::short_id(&s.session)),
                    };
                    let status = report.statuses.get(&s.session);
                    let cost = status.and_then(|s| s.cost_micros);
                    let note = cost.map(|c| format!("{} in all", format_cost(c)));
                    (label, note, s)
                })
                .collect();
            sessions.sort_by(|a, b| a.0.cmp(&b.0));
            for (label, note, s) in sessions {
                rows.push(Row {
                    note,
                    ..row(label, false, &pick(&s.periods), None)
                });
                rows.extend(model_rows(&s.models, None, pick, pick_cost, true));
            }
            (!rows.is_empty()).then_some(Section {
                account: None,
                title,
                rows,
            })
        })
        .collect()
}

/// A row without figures, over the whole width.
fn text_row(label: String, note: Option<String>, indent: bool) -> Row {
    Row {
        label,
        note,
        indent,
        cells: Default::default(),
    }
}

fn mean_row(label: String, spend: Spend) -> Row {
    let cost = spend.cost_micros;
    Row {
        label,
        note: None,
        indent: true,
        cells: [
            format_tokens(spend.stored),
            format_tokens(spend.output),
            format_tokens(spend.reread),
            String::new(),
            cost.map_or_else(|| NONE.to_owned(), format_cost),
        ],
    }
}

fn pair_rows(what: &str, pair: &Pair) -> Vec<Row> {
    let (before, after) = (pair.before, pair.after);
    match (before.mean, after.mean) {
        (Some(b), Some(a)) => vec![
            mean_row(format!("{} {what} before", before.count), b),
            mean_row(format!("{} {what} after", after.count), a),
        ],
        _ => vec![text_row(
            format!("{what}: {} before, {} after", before.count, after.count),
            Some(NOT_ENOUGH.to_owned()),
            true,
        )],
    }
}

/// The part "Changes"; `None` while nothing is marked.
pub fn changes_section(report: &Report) -> Option<Section> {
    let mut rows = Vec::new();
    for change in &report.changes {
        let day = change.at.split('T').next().unwrap_or_default();
        rows.push(text_row(change.name.clone(), Some(day.to_owned()), false));
        if change.groups.is_empty() {
            let label = "Tickets: 0 before, 0 after".to_owned();
            rows.push(text_row(label, Some(NOT_ENOUGH.to_owned()), true));
        }
        for group in &change.groups {
            let path = std::path::Path::new(&group.project);
            let project = path.file_name().map_or_else(
                || group.project.clone(),
                |n| n.to_string_lossy().into_owned(),
            );
            let label = format!("{project}, difficulty {}", group.difficulty);
            rows.push(text_row(label, None, false));
            rows.extend(pair_rows("Tickets", &group.tickets));
            rows.extend(pair_rows("Sessions", &group.sessions));
        }
    }
    (!rows.is_empty()).then_some(Section {
        account: None,
        title: CHANGES,
        rows,
    })
}

/// Reads files: not for the UI thread.
fn load_changes(ws: &Workspace, dirs: &Dirs) -> Result<Report> {
    let settings = Settings::load_from(dirs)?;
    let mut index = Index::open(ws, dirs)?;
    savings::report(ws, dirs, &mut index, &settings.external_prefixes)
}

pub struct UsagePanel {
    area: Entity<TerminalArea>,
    changes: Option<Section>,
    loading: Option<Task<()>>,
    window: WindowId,
    open: bool,
    focus: FocusHandle,
    prior: Option<FocusHandle>,
    /// Whether a point is on what opens the panel, which closes it by itself.
    on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
}

impl UsagePanel {
    pub fn new(
        area: Entity<TerminalArea>,
        window: WindowId,
        on_opener: Box<dyn Fn(Point<Pixels>) -> bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&area, |this, area, cx| {
            let area = area.read(cx);
            if area.cards_open() && area.cards_window() == this.window {
                this.open = false;
            }
            cx.notify();
        })
        .detach();
        Self {
            area,
            changes: None,
            loading: None,
            window,
            open: false,
            focus: cx.focus_handle(),
            prior: None,
            on_opener,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// A click on what opens it: opens it, or collapses it back.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return self.dismiss(window, cx);
        }
        let id = self.window;
        self.area.update(cx, |a, acx| {
            if a.cards_open() && a.cards_window() == id {
                a.set_cards_open(false, acx);
            }
        });
        self.open = true;
        self.prior = window.focused(cx);
        window.focus(&self.focus, cx);
        self.load(cx);
        cx.notify();
    }

    /// Reads the part "Changes" again, in the background.
    fn load(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let Some(ws) = area.workspace().cloned() else {
            return;
        };
        let dirs = area.dirs().clone();
        let report = cx.background_spawn(async move { load_changes(&ws, &dirs) });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let section = match report.await {
                Ok(report) => changes_section(&report),
                Err(e) => Some(Section {
                    account: None,
                    title: CHANGES,
                    rows: vec![text_row(format!("Not read: {e}"), None, false)],
                }),
            };
            let _ = this.update(cx, |this, cx| {
                this.changes = section;
                cx.notify();
            });
        }));
    }

    /// Closes on Esc or a second click: the keyboard goes back where it was.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prior) = self.prior.take() {
            window.focus(&prior, cx);
        }
        self.open = false;
        cx.notify();
    }

    #[cfg(test)]
    pub fn group_labels(&self) -> Vec<Vec<String>> {
        Vec::new()
    }

    /// The table as it is now.
    pub fn sections(&self, cx: &gpui::App) -> Vec<Section> {
        let area = self.area.read(cx);
        let chips = area.chips();
        let further = area.settings().map(|s| s.accounts).unwrap_or_default();
        let mut sections = by_account(area.usage(), area.account_names(), &further, |session| {
            let chip = chips.iter().find(|c| c.session == session)?;
            area.numbers().get(chip.terminal)
        });
        sections.extend(self.changes.clone());
        sections
    }
}

fn line(row: Row, theme: &Theme, head: bool) -> AnyElement {
    let muted = theme.muted_foreground;
    let figures = row.cells.iter().any(|c| !c.is_empty());
    div()
        .flex()
        .items_center()
        .gap(space::XS)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(row.indent, |d| d.pl(space::MD))
                .child(div().truncate().child(row.label))
                .children(
                    row.note
                        .map(|n| div().truncate().text_color(muted).child(n)),
                ),
        )
        .children(
            row.cells
                .into_iter()
                .filter(|_| figures)
                .map(|c| div().flex_none().w(px(CELL)).text_right().child(c)),
        )
        .when(head || row.indent, |d| d.text_color(muted))
        .into_any_element()
}

impl Render for UsagePanel {
    /// At `if this.open && !(this.on_opener)(ev.position)`: The keyboard goes back first: what is
    /// pressed may then take it.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let sections = self.sections(cx);
        let empty = sections.is_empty();
        let body = sections.into_iter().flat_map(|s| {
            let account = s.account.map(|(name, edge)| {
                let edge = edge.and_then(|c| colour(&c, theme.mode.is_dark()));
                div()
                    .pt(space::SM)
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .children(edge.map(|c| div().flex_none().w(px(3.0)).h(px(12.0)).bg(c)))
                    .child(div().truncate().child(name))
                    .into_any_element()
            });
            let title = div()
                .pt(space::SM)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(SharedString::from(s.title))
                .into_any_element();
            let changes = s.title == CHANGES;
            let columns = if changes { CHANGE_COLUMNS } else { COLUMNS };
            let head = Row {
                label: String::new(),
                note: None,
                indent: false,
                cells: columns.map(str::to_owned),
            };
            let head = line(head, &theme, true);
            let rows = s.rows.into_iter().map(|r| line(r, &theme, false));
            let hint = changes.then(|| {
                div()
                    .text_color(theme.muted_foreground)
                    .child(HINT)
                    .into_any_element()
            });
            account
                .into_iter()
                .chain([title, head])
                .chain(rows)
                .chain(hint)
                .collect::<Vec<_>>()
        });
        let body: Vec<AnyElement> = body.collect();

        div()
            .id("usage-panel")
            .key_context("KilnPanel")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ClosePanel, window, cx| this.dismiss(window, cx)))
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if this.open && !(this.on_opener)(ev.position) {
                    this.dismiss(window, cx);
                }
            }))
            .occlude()
            .w(px(USAGE_WIDTH))
            .p(space::SM)
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .text_size(text::SMALL)
            .text_color(theme.foreground)
            .child(
                div()
                    .id("usage-scroll")
                    .flex()
                    .flex_col()
                    .gap(space::XS)
                    .max_h(px(440.0))
                    .children(body)
                    .when(empty, |d| d.child("No usage in the last 7 days."))
                    .overflow_y_scrollbar(),
            )
            .child(crate::ui::paint_probe("usage-panel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::usage::{SessionStatus, SessionUsage};

    fn periods(today: u64, week: u64) -> Periods {
        let tokens = |input| Tokens {
            input,
            output: input / 10,
            cache_read: input,
            cache_creation: 0,
        };
        Periods {
            today: tokens(today),
            window: Tokens::default(),
            week: tokens(week),
        }
    }

    fn group_cells(
        today: (u64, u64),
        cost_today: Option<u64>,
        week: (u64, u64),
        cost_week: Option<u64>,
    ) -> Vec<[String; 4]> {
        let tokens = |(input, output)| Tokens {
            input,
            output,
            ..Tokens::default()
        };
        let used = GroupUse {
            label: "kiln".to_owned(),
            today: tokens(today),
            week: tokens(week),
            cost_today,
            cost_week,
        };
        let group = group_of("Repositories", "", vec![used]);
        group.rows.into_iter().map(|r| r.cells).collect()
    }

    #[test]
    fn a_group_row_has_four_figures() {
        let got = group_cells((1000, 100), Some(10000), (11000, 500), Some(1_234_000));
        assert_eq!(got, [["1.1k", "~$0.01", "12k", "~$1.23"]]);
    }

    #[test]
    fn nothing_today_is_a_dash() {
        let got = group_cells((0, 0), None, (500, 0), None);
        assert_eq!(got, [[NONE, NONE, "500", NONE]]);
    }

    #[test]
    fn the_table_has_no_session_rows() {
        let models: BTreeMap<String, Periods> =
            [("claude-opus-5-6".to_owned(), periods(100, 100))].into();
        let report = UsageReport {
            models: models.clone(),
            sessions: vec![SessionUsage {
                session: "0123456789".into(),
                periods: periods(100, 100),
                models,
            }],
            ..UsageReport::default()
        };
        let got = table(&report, |_| None);
        let today = got.iter().find(|s| s.title == "Today").expect("Today");
        let labels: Vec<&str> = today.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Opus 5.6"]);
        assert!(
            got.iter()
                .flat_map(|s| &s.rows)
                .all(|r| !r.label.starts_with("Session "))
        );
    }

    #[test]
    fn an_unread_index_says_why() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let ws = Workspace::init(dir.path(), "kiln").expect("init Workspace");
        let data = dir.path().join("data");
        std::fs::write(&data, "").expect("a file");
        let dirs = Dirs::new(dir.path().join("config"), data);
        let got = load_groups(&ws, &dirs, &UsageReport::default());
        assert!(got.is_err_and(|why| !why.is_empty()));
    }

    #[test]
    fn changes_show_the_counts_and_figures_only_with_enough() {
        use kiln_core::savings::{Change, Group, Side};
        let side = |count, mean| Side { count, mean };
        let spend = Spend {
            output: 100,
            stored: 2000,
            reread: 3000,
            cost_micros: None,
        };
        let report = Report {
            prices_date: "2026-01-01",
            changes: vec![Change {
                at: "2026-01-02T03:04:05Z".into(),
                name: "by hand".into(),
                groups: vec![Group {
                    project: "repos/app".into(),
                    difficulty: 2,
                    tickets: Pair {
                        before: side(5, Some(spend)),
                        after: side(6, Some(spend)),
                    },
                    sessions: Pair {
                        before: side(2, None),
                        after: side(9, None),
                    },
                }],
            }],
        };
        let rows = changes_section(&report).unwrap().rows;
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "by hand",
                "app, difficulty 2",
                "5 Tickets before",
                "6 Tickets after",
                "Sessions: 2 before, 9 after",
            ]
        );
        assert_eq!(rows[0].note.as_deref(), Some("2026-01-02"));
        assert_eq!(rows[2].cells, ["2k", "100", "3k", "", NONE]);
        assert_eq!(rows[4].note.as_deref(), Some(NOT_ENOUGH));
        let none = Report {
            changes: Vec::new(),
            ..report
        };
        assert_eq!(changes_section(&none), None);
    }

    /// At `assert_eq!(titles, ["Today", "7 days"]);`: Nothing in the 5-hour window.
    #[test]
    fn a_part_per_account_and_one_account_looks_as_before() {
        let used = UsageReport {
            models: [("claude-opus-5-6".to_owned(), periods(100, 100))].into(),
            ..UsageReport::default()
        };
        let plain = by_account(&used, &[], &[], |_| None);
        assert_eq!(plain, table(&used, |_| None));

        let report = UsageReport {
            accounts: [
                (None, used.clone()),
                (Some("gone".to_owned()), used.clone()),
            ]
            .into(),
            ..used.clone()
        };
        let work = Account {
            id: "work".into(),
            name: "Work".into(),
            colour: "teal".into(),
            dir: None,
            extra: Default::default(),
        };
        let settings = Settings {
            accounts: vec![work],
            ..Settings::default()
        };
        let names =
            kiln_core::accounts::account_names(&settings, &|_| None, &|_| Default::default());
        let heads: Vec<String> = by_account(&report, &names, &settings.accounts, |_| None)
            .into_iter()
            .filter_map(|s| s.account.map(|(name, _)| name))
            .collect();
        assert_eq!(heads, ["Main account", "A removed account"]);
    }

    #[test]
    fn rows_per_model_then_per_session_for_each_period_with_use() {
        let models: BTreeMap<String, Periods> = [
            ("claude-haiku-5-5".to_owned(), periods(0, 100)),
            ("claude-opus-5-6".to_owned(), periods(1000, 1000)),
        ]
        .into();
        let report = UsageReport {
            models: models.clone(),
            model_costs: [(
                "claude-opus-5-6".to_owned(),
                ModelCost {
                    today: 2_000_000,
                    window: 0,
                    week: 3_000_000,
                },
            )]
            .into(),
            sessions: vec![
                SessionUsage {
                    session: "0123456789".into(),
                    periods: periods(0, 100),
                    models: [("unknown".to_owned(), periods(0, 100))].into(),
                },
                SessionUsage {
                    session: "numbered".into(),
                    periods: periods(1000, 1000),
                    models,
                },
            ],
            statuses: [(
                "numbered".to_owned(),
                SessionStatus {
                    cost_micros: Some(1_250_000),
                    ..SessionStatus::default()
                },
            )]
            .into(),
            ..UsageReport::default()
        };
        let got = table(&report, |s| (s == "numbered").then_some(3));
        let titles: Vec<&str> = got.iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Today", "7 days"]);
        let today: Vec<(&str, bool)> = got[0]
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.indent))
            .collect();
        assert_eq!(
            today,
            [
                ("Opus 5.6", false),
                ("Session 3", false),
                ("Opus 5.6", true),
            ]
        );
        assert_eq!(got[0].rows[0].cells, ["2k", "100", "1k", "50%", "~$2.00"]);
        assert_eq!(got[0].rows[1].cells[4], NONE);
        assert_eq!(got[0].rows[1].note.as_deref(), Some("~$1.25 in all"));
        let week: Vec<&str> = got[1].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            week,
            [
                "Opus 5.6",
                "Haiku 5.5",
                "Session 3",
                "Opus 5.6",
                "Haiku 5.5",
                "Session 456789",
                "Unknown model",
            ]
        );
    }
}
