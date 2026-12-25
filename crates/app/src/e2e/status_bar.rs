//! The status bar with a Claude Session and the usage Claude Code reports for it, and the folder
//! line above each terminal.

use gpui::{Entity, KeyDownEvent, KeyUpEvent, PlatformInput, point, px};
use kiln_core::cards::{Card, CardKind, CardStore};
use kiln_core::layout::Axis;
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::settings::Settings;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::scroll::{down, up};
use crate::cards_model::{CardFilter, PanelTarget};
use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use super::settings::resize;
use crate::live_card::vitals_of;
use crate::session_bar::Launch;
use crate::terminal_header::{PLACE_LINE, place_line};
use crate::ticker::Ticker;
use crate::tokens::space;

/// A window `width` wide with a Claude Session whose statusline has reported.
///
/// At `tickets_enabled: binding != Binding::Scratch`: Without Tickets every Session reads as
/// Scratch.
///
/// At `let now = …`: Times that round to the same words for the next minute.
pub(super) fn claude_with_usage(
    name: &str,
    width: f32,
    binding: Binding,
) -> (Harness, Entity<Ticker>) {
    hook_beside_this_test();
    let mut h = Harness::sized(name, width);
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        tickets_enabled: binding != Binding::Scratch,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = h.root.join("ws");
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(cwd);
            match binding {
                Binding::Scratch => a.start(MAIN_WINDOW, Launch::Claude, None, cx),
                binding => {
                    a.start_session(MAIN_WINDOW, binding, cx)
                        .expect("a Session");
                }
            }
        });
    });
    h.wait_for("the Session's tab", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (_, t) = active(&mut h, &area);
    wait_agent(&mut h, &t);
    wait_greeting(&mut h, &t);
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| !a.chips().is_empty())
    });
    let session = area.read_with(&h.cx, |a, _| a.chips()[0].session.clone());

    let now = OffsetDateTime::now_utc().unix_timestamp();
    let payload = format!(
        r#"{{"session_id":"c1","model":{{"id":"claude-opus-5-6","display_name":"Opus 5.6"}},"context_window":{{"used_percentage":78}},"cost":{{"total_cost_usd":1.25,"total_lines_added":156,"total_lines_removed":23}},"prompt_cache":{{"warm":true,"ttl":"1h","expires_at":{}}},"rate_limits":{{"five_hour":{{"used_percentage":93,"resets_at":{}}},"seven_day":{{"used_percentage":41,"resets_at":{}}}}}}}"#,
        now + 42 * 60,
        now + 135 * 60,
        now + 76 * 3600,
    );
    let ts = OffsetDateTime::now_utc()
        .format(&kiln_core::time::format_description::well_known::Rfc3339)
        .expect("a time");
    let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{session}","payload":{payload}}}"#);
    let dir = h.dirs.statusline_dir();
    std::fs::create_dir_all(&dir).expect("statusline dir");
    std::fs::write(dir.join(format!("{session}.json")), line).expect("a snapshot");

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let texts = |h: &Harness| -> Vec<String> {
        ticker.read_with(&h.cx, |t, cx| {
            t.segments(cx).into_iter().map(|s| s.text()).collect()
        })
    };
    h.wait_for("the Session's usage", |h| {
        texts(h).iter().any(|t| t == "context 78%")
    });
    (h, ticker)
}

/// At `let binding = Binding::External`: Bound, so that the bar has its place buttons, and with a
/// card, so that it has a chip.
///
/// At `h.settle();`: What fits is decided from the last paint.
#[test]
fn a_900_px_window_has_no_overlap() {
    let binding = Binding::External {
        id: "EXT-1".to_owned(),
        url: "https://example.com/1".to_owned(),
    };
    let (mut h, ticker) = claude_with_usage("status-narrow", 900.0, binding);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let card = Card::new(CardKind::Decision, "Pick one", workspace_key_of(&ws));
    CardStore::new(h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
    h.wait_for("the chip and the buttons", |h| {
        ticker.read_with(&h.cx, |t, cx| {
            !t.items(cx).is_empty() && t.painted("places").is_some()
        })
    });
    h.settle();
    h.settle();
    let painted = |key: &str| {
        ticker
            .read_with(&h.cx, |t, _| t.painted(key))
            .unwrap_or_else(|| panic!("{key} is not painted"))
    };
    let chip_id = ticker.read_with(&h.cx, |t, cx| t.items(cx)[0].id.clone());
    let (strip, places) = (painted("strip"), painted("places"));
    let (chips, usage) = (painted("chips"), painted("usage"));
    let chip = painted(&chip_id);
    assert!(strip.right() <= px(900.0), "strip {strip:?}");
    assert!(
        places.left() >= strip.left() && places.right() <= chips.left(),
        "places {places:?}, chips {chips:?}"
    );
    assert!(
        chips.right() <= usage.left() && usage.right() <= strip.right(),
        "chips {chips:?}, usage {usage:?} in {strip:?}"
    );
    assert!(
        chip.left() >= chips.left() && chip.right() <= chips.right(),
        "chip {chip:?} in {chips:?}"
    );
    h.screenshot_pending("status-bar-narrow");
    h.finish();
}

/// At `let panel = ticker.read_with(&h.cx, |t, _| …`: The models open the usage table; Esc, and
/// then a press elsewhere, close it.
///
/// At `h.focus_app();`: By keyboard: Tab to it, then Enter.
///
/// At `let key = …`: A keyboard click is the key going down and up.
///
/// At `if !is_open(&h)`: What another stop opened is closed again, so the walk goes on past it.
#[test]
fn usage_of_the_focused_claude_session_is_in_the_bar() {
    let (mut h, ticker) = claude_with_usage("status-bar", 1100.0, Binding::Scratch);
    let texts = |h: &Harness| -> Vec<String> {
        ticker.read_with(&h.cx, |t, cx| {
            t.segments(cx).iter().map(|s| s.text()).collect()
        })
    };
    let shown = texts(&h);
    for want in ["Opus 5.6", "cache 42m", "5h 93%"] {
        assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}");
    }
    let resets = ticker.read_with(&h.cx, |t, cx| t.segments(cx)[0].reset.clone());
    assert_eq!(resets.as_deref(), Some("resets in 2h 15m"));
    h.screenshot_pending("status-bar");

    let panel = ticker.read_with(&h.cx, |t, _| t.usage_panel().clone());
    let is_open = |h: &Harness| panel.read_with(&h.cx, |p, _| p.is_open());
    let models = ticker
        .read_with(&h.cx, |t, _| t.painted("usage-models"))
        .expect("the models in the bar")
        .center();
    let click = |h: &mut Harness, at| {
        down(h, at);
        up(h, at);
    };
    click(&mut h, models);
    assert!(is_open(&h), "a click opens the table");
    h.press("escape");
    assert!(!is_open(&h), "Esc closes it");
    click(&mut h, models);
    click(&mut h, models);
    assert!(!is_open(&h), "a second click closes it");
    click(&mut h, models);
    click(&mut h, point(px(500.0), px(200.0)));
    assert!(!is_open(&h), "a press outside closes it");

    resize(&mut h, 1600.0, 700.0);
    h.focus_app();
    let mut tabs = 0;
    while !is_open(&h) {
        assert!(tabs < 40, "the models are no tab stop");
        h.update(|window, cx| window.focus_next(cx));
        h.settle();
        let key = gpui::Keystroke::parse("enter").expect("keystroke");
        h.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: key.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        });
        h.settle();
        tabs += 1;
        if !is_open(&h) {
            h.press("escape");
        }
    }
    h.press("escape");
    assert!(!is_open(&h));

    h.finish();
}

#[test]
fn a_cleared_conversation_shows_no_context_in_the_bar_or_on_the_card() {
    let (mut h, ticker) = claude_with_usage("status-bar-clear", 1000.0, Binding::Scratch);
    let area = area(&mut h);
    let session = area.read_with(&h.cx, |a, _| a.sessions()[0].id.clone());
    let at = OffsetDateTime::now_utc();
    let ts = at
        .format(&kiln_core::time::format_description::well_known::Rfc3339)
        .expect("a time");
    let line = format!(
        r#"{{"v":1,"ts":"{ts}","session":"{session}","payload":{{"hook_event_name":"SessionStart","source":"clear"}}}}"#
    );
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    kiln_core::events::append_line(&log, &format!("{line}\n")).expect("event log");
    h.wait_for("the hook event", |h| {
        area.read_with(&h.cx, |a, _| {
            a.attention().get(&session).is_some_and(|a| a.cleared)
        })
    });
    let shown: Vec<String> = ticker.read_with(&h.cx, |t, cx| {
        t.segments(cx).iter().map(|s| s.text()).collect()
    });
    assert!(!shown.iter().any(|t| t.starts_with("context")), "{shown:?}");
    let vitals = area.read_with(&h.cx, |a, _| vitals_of(a, &a.sessions()[0]));
    assert_eq!(vitals, (None, None));
    h.finish();
}

#[test]
fn a_focused_shell_names_no_model_and_the_card_button_opens_and_closes() {
    let (mut h, ticker) = claude_with_usage("status-bar-shell", 1000.0, Binding::Scratch);
    let area = area(&mut h);
    let claude = area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW));
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.wait_for("the shell in front", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW) != claude)
    });
    h.settle();
    let shown: Vec<String> = ticker.read_with(&h.cx, |t, cx| {
        t.segments(cx).iter().map(|s| s.text()).collect()
    });
    assert!(!shown.iter().any(|t| t.starts_with("Opus")), "{shown:?}");

    let button = ticker
        .read_with(&h.cx, |t, _| t.painted("cards"))
        .expect("the card button with no card open")
        .center();
    for want in [true, false] {
        down(&mut h, button);
        up(&mut h, button);
        h.settle();
        assert_eq!(area.read_with(&h.cx, |a, _| a.cards_open()), want);
    }
    h.finish();
}

#[test]
fn the_card_button_opens_and_closes_from_one_place() {
    let (mut h, ticker) = claude_with_usage("status-bar-cards", 1000.0, Binding::Scratch);
    let area = area(&mut h);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let card = Card::new(CardKind::Decision, "Pick one", workspace_key_of(&ws));
    CardStore::new(h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
    h.wait_for("the card", |h| {
        ticker.read_with(&h.cx, |t, cx| !t.items(cx).is_empty())
    });
    h.settle();
    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window")
        .read_with(&h.cx, |w, _| w.cards_panel().clone());
    let button = ticker
        .read_with(&h.cx, |t, _| t.painted("cards"))
        .expect("the card button")
        .center();
    down(&mut h, button);
    up(&mut h, button);
    h.settle();
    assert!(area.read_with(&h.cx, |a, _| a.cards_open()));
    assert_eq!(
        panel.read_with(&h.cx, |p, _| p.view()),
        PanelTarget::Cards(CardFilter::Decisions)
    );
    panel.update(&mut h.cx, |p, pcx| {
        p.show(PanelTarget::Retro, p.origin(), pcx)
    });
    h.settle();
    down(&mut h, button);
    up(&mut h, button);
    h.settle();
    assert!(!area.read_with(&h.cx, |a, _| a.cards_open()));
    h.finish();
}

#[test]
fn with_more_accounts_the_bar_names_whose_figures_it_shows() {
    let (mut h, ticker) = claude_with_usage("status-bar-account", 1000.0, Binding::Scratch);
    let area = area(&mut h);
    let first = |h: &Harness| -> String {
        ticker.read_with(&h.cx, |t, cx| {
            t.segments(cx)
                .first()
                .map(crate::status_bar_model::Segment::text)
                .unwrap_or_default()
        })
    };
    assert!(first(&h).starts_with("5h"), "{}", first(&h));

    let mut settings = Settings::load_from(&h.dirs).expect("settings");
    settings.accounts = vec![kiln_core::settings::Account {
        id: "work".into(),
        name: "Work".into(),
        colour: "teal".into(),
        dir: None,
        extra: Default::default(),
    }];
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| area.update(cx, |a, _| a.set_context(ws, settings)));
    assert_eq!(first(&h), "Main account");

    let claude = area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW));
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.wait_for("the shell in front", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW) != claude)
    });
    h.settle();
    assert_eq!(first(&h), "Main account");
    h.finish();
}

/// At `for (id, terminal) in [&first, &second]`: The line takes its height off the top of the grid
/// and off its rows. The pane bounds are those inside its border.
#[test]
fn each_pane_shows_its_folder_above_the_terminal() {
    let mut h = Harness::new("place-line");
    h.open_workspace();
    let area = area(&mut h);
    let dirs = [h.root.join("alpha-folder"), h.root.join("beta-folder")]
        .map(|d| std::path::absolute(d).expect("absolute"));
    for dir in &dirs {
        std::fs::create_dir_all(dir).expect("folder");
    }
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let first = active(&mut h, &area);
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second terminal", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW) != Some(first.0)
        })
    });
    let second = active(&mut h, &area);
    for ((_, t), dir) in [&first, &second].into_iter().zip(&dirs) {
        t.write(format!("cd \"{}\"\r", dir.display()).as_bytes());
    }
    let folder =
        |h: &Harness, id| area.read_with(&h.cx, |a, _| place_line(a.header(id), None).folder);
    h.wait_for("both folders", |h| {
        [(first.0, "alpha-folder"), (second.0, "beta-folder")]
            .into_iter()
            .all(|(id, name)| folder(h, id).is_some_and(|f| f.ends_with(name)))
    });
    h.settle();

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let bar = ticker.read_with(&h.cx, |t, cx| t.segments(cx));
    assert!(
        bar.iter().all(|s| !s.text().contains("-folder")),
        "no folder in the status bar: {bar:?}"
    );

    for (id, terminal) in [&first, &second] {
        let (pane, view) = area.read_with(&h.cx, |a, _| {
            let pane = a.layout().pane_of(*id).expect("pane");
            let bounds = a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)];
            (bounds, a.terminal_view(*id).expect("view"))
        });
        let (top, cell) = view.read_with(&h.cx, |v, _| v.rows_at());
        let above = PLACE_LINE + space::SM.as_f32();
        assert_eq!(top, pane.top() + px(above));
        let height = pane.size.height.as_f32() - above - space::SM.as_f32();
        // A display-sized count of rows.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rows = (height / cell) as usize;
        assert_eq!(terminal.with_model(|m| m.size().lines), rows);
    }
    h.finish();
}
