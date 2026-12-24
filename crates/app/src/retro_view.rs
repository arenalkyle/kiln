//! The retro in the app (Phase 62): the queue that reads ended Sessions in the background, and
//! the view in the card panel. All reading and every call to `claude` is off the UI thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Entity, IntoElement, Render, SharedString, Window, div, prelude::*};
use gpui_component::ActiveTheme as _;
use kiln_core::cards::{Card, CardStore};
use kiln_core::index::Index;
use kiln_core::retro::outside::{self, Looked};
use kiln_core::retro::patterns::{self, Pattern};
use kiln_core::retro::raise;
use kiln_core::retro::score::plain;
use kiln_core::retro::store::{self, LIMIT_PERCENT, Retro, RetroRecord};
use kiln_core::session::{SessionRecord, workspace_key_of};
use kiln_core::time::{Duration as Span, OffsetDateTime};
use kiln_core::usage::UsageStore;
use kiln_core::{Dirs, Settings, Workspace};

use crate::cards_panel::{UserConfig, quiet, scrolling};
use crate::terminal_area::TerminalArea;
use crate::tokens::{space, text};

/// How often the queue looks at the switches.
const TICK: Duration = Duration::from_secs(30);
/// A pass over the waiting Sessions is made at the first tick and then every this many.
const PASS_EVERY: u32 = 10;

fn five_hour(dirs: &Dirs) -> Option<u32> {
    let now = OffsetDateTime::now_utc();
    let mut usage = UsageStore::load(&dirs.usage_file());
    usage.refresh_reported(&dirs.statusline_dir(), now);
    usage
        .report(now)
        .limits
        .five_hour
        .map(|l| l.used_percentage)
}

fn switched(dirs: &Dirs) -> (bool, bool) {
    Settings::load_from(dirs).map_or((false, false), |s| {
        (s.retro.on, s.retro.on && s.retro.outside)
    })
}

fn sessions_of(ws: &Workspace, dirs: &Dirs, settings: &Settings) -> Option<Vec<SessionRecord>> {
    let mut index = Index::open(ws, dirs).ok()?;
    index
        .sync_sessions(dirs, &settings.external_prefixes)
        .ok()?;
    index.sessions().ok()
}

/// Raises the cards that are due, unless the usage limit is too full for the calls a draft makes.
fn raise_due(ws: &Workspace, dirs: &Dirs, settings: &Settings, mut sessions: Vec<SessionRecord>) {
    if !switched(dirs).0 || five_hour(dirs).is_some_and(|p| p > LIMIT_PERCENT) {
        return;
    }
    sessions.extend(outside::sessions(ws, dirs));
    // A failure shows as no card; the next pass tries again.
    let _ = raise::raise(ws, dirs, settings, &sessions, OffsetDateTime::now_utc());
}

/// One pass: the waiting Sessions, those outside Kiln, then the cards.
fn pass(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    first: Option<&Path>,
    looked: &mut Looked,
) {
    let Some(sessions) = sessions_of(ws, dirs, settings) else {
        return;
    };
    let now = OffsetDateTime::now_utc;
    let full = || five_hour(dirs);
    let mut retro = Retro::new(ws, dirs, settings, &sessions);
    // What stops a pass (a failed call, another retro running) is tried again by the next.
    let _ = retro.run_while(now, full, || switched(dirs).0);
    if settings.retro.outside {
        let _ = retro.run_outside(first, looked, now, full, || switched(dirs).1);
    }
    drop(retro);
    raise_due(ws, dirs, settings, sessions);
}

/// Reads one ended Session the user asked for, then raises what is due. Blocks.
pub fn read_one(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    id: &str,
) -> Result<RetroRecord, String> {
    let sessions = sessions_of(ws, dirs, settings).ok_or("The Sessions cannot be read.")?;
    let record = Retro::new(ws, dirs, settings, &sessions)
        .read_asked(id, OffsetDateTime::now_utc())
        .map_err(|e| e.to_string())?;
    raise_due(ws, dirs, settings, sessions);
    Ok(record)
}

/// The first account's config folder.
fn first_folder(dirs: &Dirs, cx: &gpui::App) -> Option<PathBuf> {
    match cx.try_global::<UserConfig>() {
        Some(user) => Some(user.0.clone()),
        None => kiln_core::proposals::user_config(dirs, |k| std::env::var_os(k)),
    }
}

impl TerminalArea {
    /// The retro queue. It does nothing while the switch is off.
    pub(crate) fn start_retro(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut looked = Looked::new();
            let mut ticks = 0u32;
            loop {
                cx.background_executor().timer(TICK).await;
                let Ok(context) = this.update(cx, |a, acx| {
                    a.brief_context().map(|(ws, settings, dirs)| {
                        let first = first_folder(&dirs, acx);
                        (ws, settings, dirs, first)
                    })
                }) else {
                    break;
                };
                let Some((ws, settings, dirs, first)) = context else {
                    continue;
                };
                let due = ticks.is_multiple_of(PASS_EVERY);
                ticks = ticks.wrapping_add(1);
                let mut kept = std::mem::take(&mut looked);
                looked = cx
                    .background_executor()
                    .spawn(async move {
                        // Keeps the day the outside switch was turned on, or forgets it.
                        let _ = outside::since(&dirs, &settings, OffsetDateTime::now_utc());
                        if due && settings.retro.on {
                            pass(&ws, &dirs, &settings, first.as_deref(), &mut kept);
                        }
                        kept
                    })
                    .await;
            }
        })
        .detach();
    }
}

/// What the view shows.
#[derive(Debug, Default, PartialEq)]
pub struct Overview {
    /// By project, the one read about last in front; its Sessions newest first.
    pub projects: Vec<(String, Vec<String>)>,
    /// Patterns on their way to a card.
    pub pending: Vec<String>,
    /// What was saved because of a pattern.
    pub saved: Vec<String>,
}

fn folder_name(cwd: &str) -> String {
    cwd.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("Unknown folder")
        .to_owned()
}

fn row(record: &RetroRecord, at: OffsetDateTime) -> String {
    let total = store::add_up([record]);
    let t = total.tokens;
    let tokens = t.input + t.cache_write + t.cache_read + t.output;
    let mut line = format!("{}: {}k tokens", at.date(), tokens.div_ceil(1_000));
    if let Some(cost) = total.cost_micros {
        line.push_str(&format!(
            ", ${}.{:02}",
            cost / 1_000_000,
            cost % 1_000_000 / 10_000
        ));
    }
    if let Some(d) = record.difficulty {
        line.push_str(&format!(", difficulty {d:.1}"));
    }
    if let Some(summary) = &record.summary {
        line.push_str(&format!(". {}", plain(summary)));
    }
    line
}

fn by_project(records: &[RetroRecord], sessions: &[SessionRecord]) -> Vec<(String, Vec<String>)> {
    let mut rows: Vec<(OffsetDateTime, String, String)> = records
        .iter()
        .filter_map(|r| {
            let session = sessions.iter().find(|s| s.id == r.session);
            let at = session.and_then(|s| s.ended_at).or_else(|| {
                OffsetDateTime::parse(
                    &r.read,
                    &kiln_core::time::format_description::well_known::Rfc3339,
                )
                .ok()
            })?;
            let project = folder_name(session.map_or("", |s| s.cwd.as_str()));
            Some((at, project, row(r, at)))
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.0));
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (_, project, line) in rows {
        match out.iter_mut().find(|(name, _)| *name == project) {
            Some((_, lines)) => lines.push(line),
            None => out.push((project, vec![line])),
        }
    }
    out
}

fn has_card(pattern: &Pattern, cards: &[Card]) -> bool {
    let key = pattern.key();
    cards
        .iter()
        .any(|c| c.meta["pattern"].as_str() == Some(&key))
}

/// The view's content, from the records, the Sessions of this computer and the Workspace's cards.
pub fn overview(
    records: &[RetroRecord],
    sessions: &[SessionRecord],
    cards: &[Card],
    limits: &kiln_core::settings::Retro,
    now: OffsetDateTime,
) -> Overview {
    let from = now - Span::days(i64::from(limits.days));
    let pending = patterns::count(records, sessions)
        .iter()
        .filter(|p| !has_card(p, cards))
        .filter_map(|p| {
            let seen = p.seen(from);
            (seen.times > 0).then(|| {
                format!(
                    "{}: seen {} of {} times, {} of {} Sessions",
                    plain(&p.form),
                    seen.times.min(u64::from(limits.times)),
                    limits.times,
                    seen.sessions.min(u64::from(limits.sessions)),
                    limits.sessions
                )
            })
        })
        .collect();
    let saved = cards
        .iter()
        .filter(|c| c.meta["pattern"].is_string())
        .filter(|c| {
            c.resolved
                .as_ref()
                .is_some_and(|r| raise::saved(&r.option_key))
        })
        .map(|c| plain(&c.title))
        .collect();
    Overview {
        projects: by_project(records, sessions),
        pending,
        saved,
    }
}

fn load(ws: &Workspace, dirs: &Dirs, settings: &Settings) -> Overview {
    let mut sessions = sessions_of(ws, dirs, settings).unwrap_or_default();
    sessions.extend(outside::sessions(ws, dirs));
    let key = workspace_key_of(ws);
    let mut cards = CardStore::new(dirs.cards_file())
        .load()
        .map(|c| c.cards)
        .unwrap_or_default();
    cards.retain(|c| c.workspace == key);
    overview(
        &store::records(ws),
        &sessions,
        &cards,
        &settings.retro,
        OffsetDateTime::now_utc(),
    )
}

/// The card panel's Retro view.
pub struct RetroPanel {
    area: Entity<TerminalArea>,
    /// `None` until the first read is back.
    shown: Option<Overview>,
}

impl RetroPanel {
    pub fn new(area: Entity<TerminalArea>) -> Self {
        Self { area, shown: None }
    }

    /// Reads the records again, off the UI thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some((ws, settings, dirs)) = self.area.read(cx).brief_context() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let shown = cx
                .background_executor()
                .spawn(async move { load(&ws, &dirs, &settings) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.shown = Some(shown);
                cx.notify();
            });
        })
        .detach();
    }

    /// What is on screen (tests).
    #[cfg(test)]
    pub fn shown(&self) -> Option<&Overview> {
        self.shown.as_ref()
    }
}

impl Render for RetroPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(shown) = &self.shown else {
            return quiet("Reading\u{2026}", &theme);
        };
        if *shown == Overview::default() {
            return quiet("No Session has been read yet.", &theme);
        }
        let block = |title: String, lines: &[String]| {
            div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(
                    div()
                        .text_size(text::BODY)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::from(title)),
                )
                .children(lines.iter().map(|line| {
                    div()
                        .text_size(text::CAPTION)
                        .child(SharedString::from(line.clone()))
                }))
                .into_any_element()
        };
        let mut blocks = Vec::new();
        if !shown.pending.is_empty() {
            blocks.push(block("On the way to a card".into(), &shown.pending));
        }
        if !shown.saved.is_empty() {
            blocks.push(block("Saved because of a pattern".into(), &shown.saved));
        }
        for (project, lines) in &shown.projects {
            blocks.push(block(project.clone(), lines));
        }
        scrolling(blocks).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(session: &str, read: &str) -> RetroRecord {
        serde_json::from_value(serde_json::json!({
            "v": 1, "session": session, "read": read, "used": 10, "difficulty": 2.0,
            "summary": "tests", "facts": kiln_core::retro::Facts::default(),
            "findings": [{"kind": "rule", "pattern": "read the file first",
                "action": "add a rule"}],
        }))
        .expect("a record")
    }

    #[test]
    fn records_are_by_project_and_a_pattern_counts_toward_its_card() {
        let records = [
            record("a", "2026-01-01T00:00:00Z"),
            record("b", "2026-01-02T00:00:00Z"),
        ];
        let now = OffsetDateTime::UNIX_EPOCH + Span::days(20_455);
        let limits = kiln_core::settings::Retro::default();
        let shown = overview(&records, &[], &[], &limits, now);
        assert_eq!(shown.projects.len(), 1);
        assert_eq!(shown.projects[0].1.len(), 2);
        assert!(shown.projects[0].1[0].starts_with("2026-01-02"));
        assert_eq!(
            shown.pending,
            ["read the file first: seen 2 of 3 times, 2 of 2 Sessions"]
        );
    }
}
