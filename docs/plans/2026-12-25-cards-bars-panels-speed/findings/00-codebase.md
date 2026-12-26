# Codebase notes for this plan

What a lookup would not show.

The open side panels and their widths come together in one function, which reads four different sources.
`crates/app/src/app.rs:L474`
> fn columns(&self) -> Columns {

Settings keys added since the first version are written only when they differ from the default, so a new default reaches everyone who chose nothing.
`crates/core/src/settings.rs:L482-483`
> /// Leaves out of `table` the added keys that are at their default, then puts the rejected values
> /// back where nothing else is.

UI behaviour is tested without a visible window, with the real root view.
`crates/app/src/e2e.rs:L1-2`
> //! Headless end-to-end tests: the real `AppView` in GPUI's `HeadlessAppContext` (no window is
> //! shown), driven by keystrokes and view methods, with screenshots compared to baselines.

Screenshots are compared on macOS and Linux only, so a changed look needs new baselines taken from the CI artifact, not from this PC.
`crates/app/src/e2e.rs:L5-7`
> //! - macOS (Metal) and Linux (wgpu): screenshots are compared with `crates/app/e2e/<os>/`.
> //! - Windows: no headless renderer in `gpui_platform`. The wgpu one is used when the machine
> //!   has Vulkan or GL, only to write PNGs; its output depends on the GPU, so nothing is compared.

An appended card line that an older Kiln does not know is skipped, so new record types are safe.
`docs/FORMATS.md:L607`
> - `{"type":"card_updated","id":"...","title":"...","meta":{...}}` replaces the title and `meta` of an open card; on a resolved card only a `meta` with `"undone":true` applies. An older Kiln skips it.
