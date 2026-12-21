# Working Doc and External ticket stubs

A Ticket's Working Doc is a plain file next to it, so agents and people edit it with any tool: `tickets/<id>/doc.md`, else `doc.html`. An optional `working_doc:` key in the Ticket's frontmatter overrides that with a URL (opened in the browser) or a Workspace-relative path. An External ticket (`UX-692`, in a tracker Kiln never syncs with) gets a local stub, `external/<ID>.md`, with `id`, `url`, an optional `title` and `created`, plus free notes; its Working Doc is `external/<ID>/doc.md|html`. Kiln creates the stub the first time a Session binds to the External ticket, and never overwrites it. Both formats are in `docs/FORMATS.md`.

The viewer shows markdown in a tab beside the terminals and edits one block in place: a checkbox toggle, or one paragraph, heading or list item, by replacing exactly that source byte range (every other byte stays identical, CRLF included, and a write is refused when the file changed on disk). HTML opens in the `wry`/`tao` helper process of the same binary (ADR-0003), never in a tab. Header chips, one per running Session, show the ID, a short title, the state and the repo, worktree and branch, and open the Working Doc.

## Considered Options

- **Store the stub's data only in the index**: rejected; markdown files are the source of truth (ADR-0002), and the user wants to write notes there.
- **Sessions listed in the stub**: rejected; they would churn the file and conflict in git. They come from the index.
- **Edit the whole document in a text area**: rejected for a viewer that is mostly read; block edits keep the diff to the lines the user touched.
- **Render the Working Doc in the sidebar**: rejected; it competes with the Ticket detail for width, and a tab sits beside the agent's terminal.
- **Watch the Working Doc with a file watcher**: one file does not need it; the viewer compares size and modification time twice a second.

## Consequences

- `working_doc` is now a modelled Ticket key (still round-trip safe). A file Working Doc wins only when the key is absent; the Primer follows the same resolution.
- The layout file becomes version 3: a tab may carry `doc` (a path) instead of a terminal; versions 1 and 2 are still read.
- The index schema is version 4: an `externals` table, derived from `external/*.md`.
- The Linux build needs the WebKitGTK and GTK development packages for `wry`, and the app binary doubles as the webview helper (`--webview-window`).
- Inline editing covers top-level paragraphs, headings and list items only; code, tables, quotes and nested structure are read-only in the viewer.
