use super::*;
use crate::file_view::{FileView, Prompt};

/// 18.1, File tabs: a CRLF file with a BOM is edited and saved with both kept; a change on disk
/// is not overwritten without asking; closing with unsaved changes asks first.
///
/// At `edit(cx, "fn mine() {}\n");`: Somebody else writes the file while the tab has edits.
pub(super) async fn file_tabs(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
) {
    let path = env.root.join("sample.rs");
    fs::write(&path, b"\xEF\xBB\xBFfn a() {}\r\n").unwrap_or_else(|e| fail(&e.to_string()));
    let open = |cx: &mut AsyncWindowContext| {
        area.update(cx, |a, acx| a.open_file(&path, acx))
            .unwrap_or_else(|e| fail(&e));
    };
    open(cx);
    open(cx);
    let tabs: Vec<_> = area.read_with(cx, |a, _| a.windows().terminal_ids());
    let &[tab] = tabs.as_slice() else {
        fail("opening a file twice did not give one tab");
    };
    let view: Entity<FileView> = area
        .read_with(cx, |a, _| a.file_view(tab).cloned())
        .unwrap_or_else(|| fail("no File tab"));
    wait_for(cx, "the file to load", |cx| {
        view.read_with(cx, |v, cx| v.text(cx)).as_deref() == Some("fn a() {}\n")
    })
    .await;
    wait_for(cx, "the File tab to paint", |_| has_painted("file")).await;
    if !load_open_tabs(&env.dirs)
        .iter()
        .any(|t| t.file.as_deref() == Some(path.as_path()))
    {
        fail("the File tab is not remembered");
    }

    let edit = |cx: &mut AsyncWindowContext, text: &str| {
        cx.update(|window, cx| view.update(cx, |v, cx| v.set_text(text, window, cx)))
            .unwrap_or_else(|e| fail(&e.to_string()));
        if !view.read_with(cx, |v, _| v.is_dirty()) {
            fail("an edit did not mark the tab unsaved");
        }
    };
    edit(cx, "fn b() {}\n");
    view.update(cx, |v, cx| v.save(false, cx));
    wait_for(cx, "the save", |cx| {
        !view.read_with(cx, |v, _| v.is_dirty())
    })
    .await;
    let saved = fs::read(&path).unwrap_or_else(|e| fail(&e.to_string()));
    if saved != b"\xEF\xBB\xBFfn b() {}\r\n" {
        fail(&format!("save changed the BOM or line endings: {saved:?}"));
    }
    println!("smoke: File tab saved, BOM and CRLF kept");

    edit(cx, "fn mine() {}\n");
    fs::write(&path, "fn theirs() {}\n").unwrap_or_else(|e| fail(&e.to_string()));
    view.update(cx, |v, cx| v.save(false, cx));
    wait_for(cx, "the conflict choice", |cx| {
        view.read_with(cx, |v, _| v.prompt()) == Some(Prompt::Changed)
    })
    .await;
    if fs::read_to_string(&path).ok().as_deref() != Some("fn theirs() {}\n") {
        fail("a changed file was overwritten without asking");
    }
    println!("smoke: a file changed on disk is not overwritten");

    area.update(cx, |a, acx| a.close_tab(tab, acx));
    if view.read_with(cx, |v, _| v.prompt()) != Some(Prompt::Close)
        || area.read_with(cx, |a, _| a.file_view(tab).is_none())
        || area.update(cx, |a, acx| a.confirm_quit(acx))
    {
        fail("closing or quitting with unsaved changes did not ask");
    }
    view.update(cx, |v, cx| v.discard_and_close(cx));
    wait_for(cx, "the tab to close", |cx| {
        area.read_with(cx, |a, _| a.file_view(tab).is_none())
    })
    .await;
    println!("smoke: unsaved changes ask before closing");
}
