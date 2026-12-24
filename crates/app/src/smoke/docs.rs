use super::*;
use gpui::AppContext as _;

/// Step 9, header chips, Working Doc and External ticket stubs: a Ticket Session shows a chip; its
/// Working Doc is created and shown; a checkbox toggle and a paragraph edit change only their
/// bytes; the HTML helper loads a page and exits.
///
/// At `let ticket`: A Ticket Session whose agent stays alive: its chip appears in the header bar.
///
/// At `let chip = area`: Clicking the chip selects its tab; the header reads the folder and finds
/// no Working Doc.
///
/// At `let target = DocTarget::Ticket(tid.clone());`: Open the Working Doc, creating it; the viewer
/// renders its heading.
///
/// At `if !load_open_tabs(&env.dirs)`: The doc tab is remembered by path, and a fresh area (a
/// restart) reopens it, with no terminal.
///
/// At `let body = "# Smoke chip ticket\n\nFirst …`: An agent writes the doc; the viewer reloads it.
///
/// At `let ok = doc_view.update(cx, |v, cx|`: Light edits: toggle one checkbox, replace one
/// paragraph. Nothing else changes.
///
/// At `let html = env.root.join("smoke.html");`: HTML Working Docs: the helper process loads a page
/// and is gone afterwards.
///
/// At `for source in`: Mermaid: the helper draws both kinds from the built-in library, without the
/// network.
///
/// At `let dir = ws_root.join("tickets").join(&tid);`: HTML resolves to the helper, md wins when
/// both exist.
pub(super) async fn working_docs(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::terminal_area::DocTarget;
    use kiln_core::md::{BlockKind, plain};
    use kiln_core::workdoc::{self, DocKind, WorkingDoc};

    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));

    let ticket =
        create_ticket(&ws, "Smoke chip ticket", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    let session = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Ticket Session: {e}")));
    wait_for(cx, "the header chip", |cx| {
        area.read_with(cx, |a, _| {
            a.chips().iter().any(|c| {
                c.label == tid && c.session == session.as_str() && c.title.contains("Smoke chip")
            })
        })
    })
    .await;
    println!("smoke: header chip for {tid} appeared");

    let chip = area
        .read_with(cx, |a, _| a.chips().into_iter().next())
        .unwrap_or_else(|| fail("chip vanished"));
    area.update(cx, |a, acx| a.focus_chip(&chip, acx));
    wait_for(cx, "the terminal header", |cx| {
        area.read_with(cx, |a, _| {
            a.header(chip.terminal).is_some_and(|h| h.folder.is_some())
        })
    })
    .await;
    if area.read_with(cx, |a, _| {
        a.header(chip.terminal).is_some_and(|h| h.has_doc)
    }) {
        fail("the header claims a Working Doc that does not exist");
    }

    let target = DocTarget::Ticket(tid.clone());
    area.update(cx, |a, acx| {
        a.open_working_doc(MAIN_WINDOW, &target, true, acx)
    })
    .unwrap_or_else(|e| fail(&e));
    let doc_path = ws_root.join("tickets").join(&tid).join("doc.md");
    if fs::read_to_string(&doc_path).ok().as_deref() != Some("# Smoke chip ticket\n") {
        fail("the created Working Doc is not `# <title>`");
    }
    let doc_view = area
        .read_with(cx, |a, _| {
            a.windows()
                .terminal_ids()
                .into_iter()
                .find_map(|t| a.doc_view(t).cloned())
        })
        .unwrap_or_else(|| fail("no doc tab"));
    wait_for(cx, "the viewer to paint", |_| has_painted("doc")).await;
    let heading = doc_view.read_with(cx, |v, _| {
        v.doc().and_then(|d| match &d.blocks.first()?.kind {
            BlockKind::Heading { spans, .. } => Some(plain(spans)),
            _ => None,
        })
    });
    if heading.as_deref() != Some("Smoke chip ticket") {
        fail(&format!("viewer shows {heading:?}"));
    }
    println!("smoke: Working Doc created and rendered (heading shown)");

    if !load_open_tabs(&env.dirs)
        .iter()
        .any(|t| t.doc.as_deref() == Some(doc_path.as_path()))
    {
        fail("the doc tab is not remembered");
    }
    let settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let restarted = cx
        .update(|window, cx| {
            cx.new(|cx| TerminalArea::new(&env.dirs, ws.clone(), settings, window, cx))
        })
        .unwrap_or_else(|e| fail(&e.to_string()));
    let s = restarted.read_with(cx, |a, _| a.summary());
    let tabs = restarted.read_with(cx, |a, _| a.windows().terminal_ids().len());
    if s.terminals != 0 || s.panes != 1 || tabs != 1 {
        fail(&format!("a restart gave {s:?} with {tabs} tabs"));
    }
    restarted.update(cx, |a, acx| a.close_all(acx));
    println!("smoke: a restart reopens the doc tab and no terminal");
    let tabs = area.read_with(cx, |a, _| a.windows().terminal_ids().len());
    area.update(cx, |a, acx| {
        a.open_working_doc(MAIN_WINDOW, &target, false, acx)
    })
    .unwrap_or_else(|e| fail(&e));
    if area.read_with(cx, |a, _| a.windows().terminal_ids().len()) != tabs {
        fail("opening the Working Doc twice added a tab");
    }

    let body = "# Smoke chip ticket\n\nFirst paragraph.\n\n- [ ] one\n- [ ] two\n\nTail.\n";
    fs::write(&doc_path, body).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the viewer to reload", |cx| {
        doc_view.read_with(cx, |v, _| v.text() == body)
    })
    .await;

    let ok = doc_view.update(cx, |v, cx| {
        v.toggle(2, 1, cx) && v.edit_block_text(1, "Edited **paragraph**.", cx)
    });
    if !ok {
        let e = doc_view.read_with(cx, |v, _| v.error().map(str::to_owned));
        fail(&format!("edit failed: {e:?}"));
    }
    let expected =
        "# Smoke chip ticket\n\nEdited **paragraph**.\n\n- [ ] one\n- [x] two\n\nTail.\n";
    if fs::read_to_string(&doc_path).ok().as_deref() != Some(expected) {
        fail("the edit changed more than its own bytes");
    }
    println!("smoke: checkbox toggled and paragraph edited, other bytes untouched");

    let html = env.root.join("smoke.html");
    fs::write(&html, "<!doctype html><title>t</title><h1>Kiln</h1>")
        .unwrap_or_else(|e| fail(&e.to_string()));
    let mut child = crate::webview::spawn_window(&html, true).unwrap_or_else(|e| fail(&e));
    let pid = child.id();
    let waited = cx
        .background_executor()
        .spawn(async move { crate::webview::wait_ok(&mut child, Duration::from_secs(60)) })
        .await;
    if let Err(e) = waited {
        fail(&format!("webview helper: {e}"));
    }
    if kiln_core::proc::is_alive(pid) {
        fail("the webview helper is still running");
    }
    println!("smoke: webview helper loaded the HTML doc and exited");

    for source in [
        "flowchart LR\n  app --> core\n  cli --> core\n  hook --> core\n",
        "sequenceDiagram\n  Agent->>Kiln: hook event\n  Kiln-->>User: card\n",
    ] {
        let mut child =
            crate::webview::spawn_diagram(source, false, true).unwrap_or_else(|e| fail(&e));
        let waited = cx
            .background_executor()
            .spawn(async move { crate::webview::wait_ok(&mut child, Duration::from_secs(60)) })
            .await;
        if let Err(e) = waited {
            fail(&format!("diagram helper: {e}"));
        }
    }
    println!("smoke: webview helper drew a flowchart and a sequence diagram");

    mock_up_reaches_nothing(cx, ws_root).await;

    let dir = ws_root.join("tickets").join(&tid);
    fs::write(dir.join("doc.html"), "<p>x</p>").unwrap_or_else(|e| fail(&e.to_string()));
    let t = Ticket::read(&ws.tickets_dir().join(format!("{tid}.md")))
        .unwrap_or_else(|e| fail(&e.to_string()));
    if !matches!(
        workdoc::resolve_for_ticket(&ws, &t),
        Some(WorkingDoc::File {
            kind: DocKind::Markdown,
            ..
        })
    ) {
        fail("doc.md should win over doc.html");
    }

    area.update(cx, |a, acx| a.close_all(acx));
}

/// A mock-up that runs its own script and asks for the network in every way it has: the
/// listener it asks sees no connection. On macOS its scripts are off and its
/// load ends the run.
async fn mock_up_reaches_nothing(cx: &mut AsyncWindowContext, ws_root: &Path) {
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| fail(&e.to_string()));
    listener
        .set_nonblocking(true)
        .unwrap_or_else(|e| fail(&e.to_string()));
    let at = listener
        .local_addr()
        .unwrap_or_else(|e| fail(&e.to_string()));
    let folder = ws_root.join("mock-up");
    let preconnect = if cfg!(target_os = "macos") {
        String::new()
    } else {
        format!(r#"<link rel="preconnect" href="http://{at}/">"#)
    };
    let page = format!(
        r#"<title>Mock-up</title>{preconnect}
<link rel="stylesheet" href="http://{at}/s.css"><img src="http://{at}/i.png">
<iframe src="http://{at}/f"></iframe><script src="own.js"></script>"#
    );
    let own = format!(
        r#"fetch("http://{at}/fetch").catch(() => {{}});
try {{ new WebSocket("ws://{at}/socket"); }} catch (error) {{}}
setTimeout(() => {{ location.href = "http://{at}/away"; }}, 500);
setTimeout(() => {{ document.title = "{done}"; }}, 3000);"#,
        done = crate::webview::MOCK_DONE
    );
    let write = |name: &str, text: &str| {
        fs::create_dir_all(&folder)
            .and_then(|()| fs::write(folder.join(name), text))
            .unwrap_or_else(|e| fail(&e.to_string()));
    };
    write("page.html", &page);
    write("own.js", &own);
    let mut child =
        crate::webview::spawn_mock(&folder.join("page.html"), true).unwrap_or_else(|e| fail(&e));
    let waited = cx
        .background_executor()
        .spawn(async move { crate::webview::wait_ok(&mut child, Duration::from_secs(60)) })
        .await;
    if let Err(e) = waited {
        fail(&format!("mock-up helper: {e}"));
    }
    if listener.accept().is_ok() {
        fail("the mock-up reached the network");
    }
    println!("smoke: webview helper ran a mock-up that reached nothing");
}
