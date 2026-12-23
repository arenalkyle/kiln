mermaid.min.js, LICENSE and THIRD_PARTY_NOTICES from the npm package `mermaid` 13.0.0
(https://github.com/mermaid-js/mermaid), unmodified, MIT.

`crates/app/src/webview.rs` builds it into kiln-desktop (about 2.7 MB) and writes it into the page
of **Show diagram**. To update: `npm pack mermaid@<version>`, copy `dist/mermaid.min.js` and the
two texts here, and change the version and hash below. The file must not contain `</script` or
`<!--` (a test checks it), as it is written inside a script element.

bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5 *mermaid.min.js
