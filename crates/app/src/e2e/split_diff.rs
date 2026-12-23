//! The diff tab in two columns.

use gpui_component::{Theme, ThemeMode};
use kiln_core::git::patch::Side;
use kiln_core::layout::DiffTarget;
use kiln_core::ui_state::load_split_diff;

use super::Harness;
use super::shots::{fixture, sample_repo};
use crate::diff_view::{DiffView, ViewState};

#[test]
fn two_columns_are_kept_and_select_on_either_side() {
    let mut h = Harness::sized("split-diff", 1300.0);
    h.open_workspace();
    let repo = fixture("split-diff").join("shop");
    sample_repo(&repo);
    // A line with no partner, so that one side is hatched.
    let file = repo.join("src/main.rs");
    let text = std::fs::read_to_string(&file).expect("main.rs");
    let added = text.replace("return;", "println!(\"signed in\");\n            return;");
    std::fs::write(&file, added).expect("main.rs");
    let area = h.area();
    let target = DiffTarget {
        repo: Some(repo.display().to_string()),
        from: Some("HEAD".into()),
        file: "src/main.rs".into(),
        ..DiffTarget::default()
    };
    let id =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_diff_tab(target, cx)))
            .expect("a diff tab");
    let view = area
        .read_with(&h.cx, |a, _| a.diff_view(id).cloned())
        .expect("diff view");
    h.wait_for("the patch", |h| {
        view.read_with(&h.cx, |v, _| matches!(v.state(), ViewState::Ready(_)))
    });
    assert!(!h.cx.update(|cx| DiffView::split_chosen(cx)));

    h.cx.update(|cx| view.update(cx, |v, cx| v.set_split(true, cx)));
    h.settle();
    assert!(load_split_diff(&h.dirs));
    assert!(h.cx.update(|cx| view.read(cx).two_columns(cx)));
    h.screenshot_pending("split-diff");

    // Rows: the header, three lines of context, then the first replaced line.
    let select = |h: &mut Harness, side| {
        h.cx.update(|cx| view.update(cx, |v, cx| v.select_line(Some(side), 4, false, cx)));
        view.read_with(&h.cx, |v, _| v.selected_text())
            .expect("a selection")
    };
    let (old, new) = (select(&mut h, Side::Left), select(&mut h, Side::Right));
    assert_ne!(old, new);

    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending("split-diff-light");
    h.finish();
}
