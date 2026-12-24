//! The Retro view of the card panel, over records written by hand.

use super::Harness;
use crate::cards_model::PanelTarget;

#[test]
fn the_retro_view_lists_what_was_read() {
    let mut h = Harness::sized("retro-view", 900.0);
    h.open_workspace();
    let folder = h.root.join("ws").join(".kiln").join("retro");
    std::fs::create_dir_all(&folder).expect("retro folder");
    let record = serde_json::json!({
        "v": 1, "session": "s1", "read": "2026-01-02T00:00:00Z", "used": 10,
        "difficulty": 2.0, "summary": "tests", "findings": [],
        "facts": kiln_core::retro::Facts::default(),
    });
    std::fs::write(folder.join("s1.json"), record.to_string()).expect("record");
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.cx.update(|cx| {
        panel.update(cx, |p, cx| p.show(PanelTarget::Retro, None, cx));
    });
    let retro = panel.read_with(&h.cx, |p, _| p.retro().clone());
    h.wait_for("the records", |h| {
        retro.read_with(&h.cx, |r, _| {
            r.shown().is_some_and(|s| s.projects.len() == 1)
        })
    });
}
