//! The usage table (P4.3.2): tokens and cost per repository and per Ticket, then tokens,
//! efficiency and cost per model for today, the 5-hour window and the last 7 days. It grows out of
//! the status bar, which owns it ([`crate::ticker`]); one panel at a time, so the card panel closes
//! for it and it for that.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, IntoElement, MouseDownEvent, Pixels, Point,
    Render, SharedString, Size, Stateful, Task, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Theme};
use kiln_core::accounts::AccountName;
use kiln_core::git::repo_info;
use kiln_core::index::{Index, ListQuery};
use kiln_core::retro::PRICES_DATE;
use kiln_core::savings::{self, HINT, NOT_ENOUGH, Pair, Report, Spend};
use kiln_core::settings::{Account, DEFAULT_STATUS_BAR_TEXT, Settings};
use kiln_core::usage::{
    ModelCost, Periods, Tokens, UNKNOWN_MODEL, UsageReport, format_cost, format_tokens,
};
use kiln_core::usage_groups::{GroupUse, by_parent_ticket, by_repository};
use kiln_core::windows::WindowId;
use kiln_core::workspace::Workspace;
use kiln_core::{Dirs, Result};

use crate::accounts_model::colour;
use crate::cards_panel::ClosePanel;
use crate::start_box::account_label;
use crate::status_bar_model::{percent_of, short_model};
use crate::terminal_area::TerminalArea;
use crate::ticker::strip_height;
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
const GROUPS: [(&str, &str); 2] = [
    ("Repositories", "No usage in the last 7 days."),
    ("Tickets", "No Tickets worked on in the last 7 days."),
];
const GROUP_ROW: f32 = 22.0;
const GROUP_ROWS: f32 = 5.0;
const MODELS_HEIGHT: f32 = 160.0;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    title: &'static str,
    empty: &'static str,
    rows: Vec<GroupRow>,
    unread: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GroupRow {
    label: String,
    cells: [String; 4],
}

type Groups = std::result::Result<[Group; 2], String>;

fn group_of(title: &'static str, empty: &'static str, uses: Vec<GroupUse>) -> Group {
    let tokens = |t: &Tokens| match t.total() {
        0 => NONE.to_owned(),
        n => format_tokens(n),
    };
    let cost = |c: Option<u64>| c.map_or_else(|| NONE.to_owned(), format_cost);
    let rows = uses
        .into_iter()
        .map(|u| GroupRow {
            cells: [
                tokens(&u.today),
                cost(u.cost_today),
                tokens(&u.week),
                cost(u.cost_week),
            ],
            label: u.label,
        })
        .collect();
    Group {
        title,
        empty,
        rows,
        unread: None,
    }
}

fn load_groups(ws: &Workspace, dirs: &Dirs, report: &UsageReport) -> Groups {
    let read = || -> Result<[Group; 2]> {
        let mut index = Index::open(ws, dirs)?;
        index.sync()?;
        let sessions = index.sessions()?;
        let tickets = index.list(&ListQuery::default())?;
        let found = RefCell::new(HashMap::<String, Option<PathBuf>>::new());
        let failed = RefCell::new(BTreeMap::<String, String>::new());
        let repo_of = |cwd: &str| {
            found
                .borrow_mut()
                .entry(cwd.to_owned())
                .or_insert_with(|| {
                    let repo = repo_info(Path::new(cwd)).unwrap_or_else(|e| {
                        failed.borrow_mut().insert(cwd.to_owned(), e.to_string());
                        None
                    });
                    repo.map(|r| r.main_checkout())
                })
                .clone()
        };
        let [repositories, worked] = GROUPS;
        let cwd_of = |id: &str| sessions.iter().find(|s| s.id == id).map(|s| &s.cwd);
        for cwd in report.sessions.iter().filter_map(|u| cwd_of(&u.session)) {
            repo_of(cwd);
        }
        let mut readable = report.clone();
        readable
            .sessions
            .retain(|u| cwd_of(&u.session).is_none_or(|cwd| !failed.borrow().contains_key(cwd)));
        let checkouts = by_repository(&readable, &sessions, &repo_of);
        let unread: Vec<String> = failed
            .borrow()
            .iter()
            .map(|(cwd, why)| format!("{cwd}: {why}"))
            .collect();
        Ok([
            Group {
                unread: (!unread.is_empty()).then(|| unread.join("; ")),
                ..group_of(repositories.0, repositories.1, checkouts)
            },
            group_of(
                worked.0,
                worked.1,
                by_parent_ticket(report, &sessions, &tickets),
            ),
        ])
    };
    read().map_err(|e| e.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    /// A day or a shortfall, on a line under its name.
    pub note: Option<String>,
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
/// ones of Settings. One account looks as it did without parts.
pub fn by_account(
    report: &UsageReport,
    names: &[AccountName],
    first_colour: &str,
    further: &[Account],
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
        .map(|id| (id, table(&report.of(id))))
        .filter(|(_, sections)| !sections.is_empty())
        .collect();
    let headed = !further.is_empty() || parts.iter().any(|(id, _)| id.is_some());
    parts
        .into_iter()
        .flat_map(|(id, mut sections)| {
            if headed && let Some(first) = sections.first_mut() {
                first.account = Some(account_label(names, first_colour, further, id));
            }
            sections
        })
        .collect()
}

type Pick = fn(&Periods) -> Tokens;
type PickCost = fn(&ModelCost) -> u64;

fn row(label: String, tokens: &Tokens, cost: u64) -> Row {
    Row {
        label,
        note: None,
        indent: false,
        cells: [
            format_tokens(tokens.input_all()),
            format_tokens(tokens.output),
            format_tokens(tokens.cache_read),
            percent_of(tokens).unwrap_or_else(|| NONE.to_owned()),
            Some(cost)
                .filter(|c| *c > 0)
                .map_or_else(|| NONE.to_owned(), format_cost),
        ],
    }
}

/// Models with use or cost in the period, most tokens first.
fn model_rows(
    models: &BTreeMap<String, Periods>,
    costs: &BTreeMap<String, ModelCost>,
    pick: Pick,
    pick_cost: PickCost,
) -> Vec<Row> {
    let cost = |id: &str| costs.get(id).map_or(0, pick_cost);
    let mut ids: Vec<&str> = models.keys().map(String::as_str).collect();
    ids.extend(
        costs
            .keys()
            .map(String::as_str)
            .filter(|id| !models.contains_key(*id)),
    );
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
            row(name, &tokens, cost(id))
        })
        .collect()
}

/// The table: for each period with anything in it, a row per model.
pub fn table(report: &UsageReport) -> Vec<Section> {
    let periods: [(&str, Pick, PickCost); 3] = [
        ("Today", |p| p.today, |c| c.today),
        ("5-hour window", |p| p.window, |c| c.window),
        ("7 days", |p| p.week, |c| c.week),
    ];
    periods
        .into_iter()
        .filter_map(|(title, pick, pick_cost)| {
            let rows = model_rows(&report.models, &report.model_costs, pick, pick_cost);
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
    groups: Option<Groups>,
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
            groups: None,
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

    /// Reads the groups and the part "Changes" again, in the background.
    fn load(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let Some(ws) = area.workspace().cloned() else {
            return;
        };
        let dirs = area.dirs().clone();
        let usage = area.usage().clone();
        let read = cx.background_spawn(async move {
            let changes = load_changes(&ws, &dirs);
            (changes, load_groups(&ws, &dirs, &usage))
        });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let (changes, groups) = read.await;
            let section = match changes {
                Ok(report) => changes_section(&report),
                Err(e) => Some(Section {
                    account: None,
                    title: CHANGES,
                    rows: vec![text_row(format!("Not read: {e}"), None, false)],
                }),
            };
            let _ = this.update(cx, |this, cx| {
                this.changes = section;
                this.groups = Some(groups);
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
        let Some(Ok(groups)) = &self.groups else {
            return Vec::new();
        };
        let labels =
            |g: &Group| -> Vec<String> { g.rows.iter().map(|r| r.label.clone()).collect() };
        groups.iter().map(labels).collect()
    }

    /// The table as it is now.
    pub fn sections(&self, cx: &gpui::App) -> Vec<Section> {
        let area = self.area.read(cx);
        let settings = area.settings().unwrap_or_default();
        let mut sections = by_account(
            area.usage(),
            area.account_names(),
            &settings.first_account_colour,
            &settings.accounts,
        );
        sections.extend(self.changes.clone());
        sections
    }
}

fn fitted(view: Size<Pixels>, bar: f32) -> (Pixels, Pixels) {
    let margins = space::SM * 2.0;
    (
        px(USAGE_WIDTH).min(view.width - margins),
        view.height - px(bar) - margins,
    )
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

fn figure(column: usize, theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(CELL))
        .pr(space::XS)
        .text_right()
        .border_color(theme.border)
        .map(|d| match column {
            2 => d.border_l_2(),
            _ => d.border_l_1(),
        })
}

fn group_head(n: usize, title: &'static str, theme: &Theme) -> AnyElement {
    let spacer = || div().flex_1().min_w_0();
    let tip = SharedString::from(format!(
        "About: list prices of {PRICES_DATE}. Cache writes at the 5-minute price."
    ));
    let days = [("Today", 0), ("7 days", 2)]
        .map(|(day, column)| figure(column, theme).w(px(CELL * 2.0)).child(day));
    let units = [0, 1, 2, 3].map(|column| {
        let cell = figure(column, theme);
        if column % 2 == 0 {
            return cell.child("Tokens").into_any_element();
        }
        let tip = tip.clone();
        cell.id(("usage-cost", n * 4 + column))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child("Cost")
            .into_any_element()
    });
    div()
        .flex()
        .flex_col()
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
        .child(
            div()
                .flex()
                .text_color(theme.muted_foreground)
                .child(spacer())
                .children(days),
        )
        .child(
            div()
                .flex()
                .text_color(theme.muted_foreground)
                .child(spacer())
                .children(units),
        )
        .into_any_element()
}

fn group_line(n: usize, i: usize, row: &GroupRow, theme: &Theme) -> AnyElement {
    let full = SharedString::from(row.label.clone());
    let name = div()
        .id(SharedString::from(format!("usage-name-{n}-{i}")))
        .flex_1()
        .min_w_0()
        .pr(space::XS)
        .truncate()
        .child(full.clone())
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx));
    let cells = row.cells.iter().enumerate();
    div()
        .flex()
        .flex_none()
        .h(px(GROUP_ROW))
        .line_height(px(GROUP_ROW))
        .child(name)
        .children(cells.map(|(column, c)| figure(column, theme).child(c.clone())))
        .into_any_element()
}

fn group_block(n: usize, read: Option<&Groups>, theme: &Theme) -> AnyElement {
    let group = match read {
        Some(Ok(groups)) => Some(&groups[n]),
        _ => None,
    };
    let (title, empty) = group.map_or(GROUPS[n], |g| (g.title, g.empty));
    let rows = group.map_or(&[][..], |g| &g.rows);
    let note = match read {
        None => Some("Reading\u{2026}".to_owned()),
        Some(Err(why)) => Some(format!("Not read: {why}")),
        Some(Ok(_)) => match group.and_then(|g| g.unread.as_ref()) {
            Some(why) => Some(format!("Not read: {why}")),
            None => rows.is_empty().then(|| empty.to_owned()),
        },
    };
    let lines = rows
        .iter()
        .enumerate()
        .map(|(i, row)| group_line(n, i, row, theme));
    div()
        .flex()
        .flex_col()
        .pt(space::SM)
        .child(group_head(n, title, theme))
        .children(note.map(|why| div().text_color(theme.muted_foreground).child(why)))
        .when(!rows.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(px(GROUP_ROWS * GROUP_ROW))
                    .children(lines)
                    .overflow_y_scrollbar()
                    .id(("usage-group", n)),
            )
        })
        .into_any_element()
}

impl Render for UsagePanel {
    /// At `if this.open && !(this.on_opener)(ev.position)`: The keyboard goes back first: what is
    /// pressed may then take it.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let settings = self.area.read(cx).settings();
        let text_size = settings.map_or(DEFAULT_STATUS_BAR_TEXT, |s| s.status_bar_text);
        let view = window.viewport_size();
        let (width, height) = fitted(view, strip_height(text_size));
        let sections = self.sections(cx);
        let groups = [0, 1].map(|n| group_block(n, self.groups.as_ref(), &theme));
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

        let root = div()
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
            .rounded(radius::LG)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .text_size(text::SMALL)
            .text_color(theme.foreground);
        panel_frame(root, width, height, groups, body).child(crate::ui::paint_probe("usage-panel"))
    }
}

fn panel_frame(
    root: Stateful<Div>,
    width: Pixels,
    height: Pixels,
    groups: [AnyElement; 2],
    body: Vec<AnyElement>,
) -> Stateful<Div> {
    root.w(width)
        .max_h(height)
        .overflow_y_scroll()
        .p(space::SM)
        .children(groups)
        .child(
            div()
                .id("usage-scroll")
                .flex()
                .flex_col()
                .gap(space::XS)
                .flex_none()
                .h_auto()
                .max_h(px(MODELS_HEIGHT))
                .children(body)
                .overflow_y_scrollbar(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::usage::SessionUsage;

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
        let got = table(&report);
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
    fn the_panel_fits_a_narrow_or_low_window() {
        let view = |w, h| Size {
            width: px(w),
            height: px(h),
        };
        assert_eq!(fitted(view(400.0, 500.0), 32.0), (px(384.0), px(452.0)));
        assert_eq!(fitted(view(1600.0, 900.0), 32.0), (px(520.0), px(852.0)));
    }

    struct LowPanel {
        scroll: gpui::ScrollHandle,
        height: f32,
    }

    impl Render for LowPanel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme().clone();
            let row = GroupRow {
                label: "kiln".to_owned(),
                cells: [NONE; 4].map(str::to_owned),
            };
            let groups: Groups = Ok(GROUPS.map(|(title, empty)| Group {
                rows: vec![row.clone(); 5],
                ..group_of(title, empty, Vec::new())
            }));
            let groups = [0, 1].map(|n| group_block(n, Some(&groups), &theme));
            let body = (0..30)
                .map(|_| div().flex_none().h(px(GROUP_ROW)).into_any_element())
                .collect();
            let root = div().id("low-panel").track_scroll(&self.scroll);
            panel_frame(root, px(USAGE_WIDTH), px(self.height), groups, body)
        }
    }

    #[gpui::test]
    fn a_low_window_scrolls_to_the_whole_model_table(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        for height in [300.0, 100.0] {
            let scroll = gpui::ScrollHandle::new();
            let handle = scroll.clone();
            let (_, cx) = cx.add_window_view(|_, _| LowPanel {
                scroll: handle,
                height,
            });
            cx.run_until_parked();
            let models = scroll.bounds_for_item(2).expect("the model table");
            assert_eq!(models.size.height, px(MODELS_HEIGHT), "{height}");
            let below = models.bottom() - scroll.bounds().bottom();
            assert!(below > px(0.0), "{height}");
            assert!(scroll.max_offset().y >= below, "{height}");
        }
    }

    #[test]
    fn a_git_error_is_not_filed_under_no_repository() {
        use kiln_core::events::{KilnEvent, append_line, kiln_line};
        use kiln_core::session::{Binding, workspace_key_of};
        let dir = tempfile::tempdir().expect("a temp dir");
        let ws = Workspace::init(dir.path().join("ws"), "kiln").expect("init Workspace");
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let broken = dir.path().join("broken");
        std::fs::create_dir_all(&broken).expect("a folder");
        std::fs::write(broken.join(".git"), "nonsense").expect("a file");
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).expect("a folder");
        let used = [
            ("0000aaaaaaaa00000001", &broken, 5000),
            ("0000aaaaaaaa00000002", &plain, 100),
        ];
        for (id, cwd, _) in used {
            let started = KilnEvent::SessionStarted {
                binding: Binding::Scratch,
                workspace: workspace_key_of(&ws),
                cwd: cwd.to_string_lossy().into_owned(),
                agent: "claude".into(),
                branch: None,
                pid: None,
                resumed_from: None,
            };
            let log = dirs.events_dir().join(format!("{id}.jsonl"));
            let line = kiln_line(id, kiln_core::time::OffsetDateTime::now_utc(), &started);
            append_line(&log, &line).expect("a log line");
        }
        let mut index = Index::open(&ws, &dirs).expect("an index");
        index.sync_sessions(&dirs, &[]).expect("sessions");
        let report = UsageReport {
            sessions: used
                .map(|(id, _, tokens)| SessionUsage {
                    session: id.into(),
                    periods: periods(tokens, tokens),
                    models: BTreeMap::new(),
                })
                .into(),
            ..UsageReport::default()
        };
        let groups = load_groups(&ws, &dirs, &report).expect("groups");
        let good = GroupRow {
            label: "No repository".to_owned(),
            cells: ["210", NONE, "210", NONE].map(str::to_owned),
        };
        assert_eq!(groups[0].rows, [good]);
        let why = groups[0].unread.as_deref().expect("a note");
        assert!(why.starts_with(&*broken.to_string_lossy()), "{why}");
        assert_eq!(groups[1].unread, None);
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
        let plain = by_account(&used, &[], "", &[]);
        assert_eq!(plain, table(&used));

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
        let heads: Vec<String> = by_account(&report, &names, "", &settings.accounts)
            .into_iter()
            .filter_map(|s| s.account.map(|(name, _)| name))
            .collect();
        assert_eq!(heads, ["Main account", "A removed account"]);
    }

    #[test]
    fn rows_per_model_for_each_period_with_use() {
        let models: BTreeMap<String, Periods> = [
            ("claude-haiku-5-5".to_owned(), periods(0, 100)),
            ("claude-opus-5-6".to_owned(), periods(1000, 1000)),
        ]
        .into();
        let report = UsageReport {
            models,
            model_costs: [(
                "claude-opus-5-6".to_owned(),
                ModelCost {
                    today: 2_000_000,
                    window: 0,
                    week: 3_000_000,
                },
            )]
            .into(),
            ..UsageReport::default()
        };
        let got = table(&report);
        let titles: Vec<&str> = got.iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Today", "7 days"]);
        let today: Vec<&str> = got[0].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(today, ["Opus 5.6"]);
        assert_eq!(got[0].rows[0].cells, ["2k", "100", "1k", "50%", "~$2.00"]);
        let week: Vec<&str> = got[1].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(week, ["Opus 5.6", "Haiku 5.5"]);
    }
}
