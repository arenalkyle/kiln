---
id: SP-36
title: Ghosts switch and model selectors in the panel
kind: code
repo: kiln
model: sonnet
depends_on: [SP-18, SP-28]
base_sha:
status: done
---
## Goal
The Ghosts panel's header turns Ghosts on or off and chooses the Build and Review models, showing the same values as Settings.

## Read first
Read only these sections.
- SPEC.md R-G3, R-G4 (grep them); decisions 011, 012, 031; `AppView::change_settings` under "Interfaces" in PLAN.md.
- `crates/app/src/ghosts_panel.rs` (L26-66) and `crates/app/src/ghosts_panel.rs` (L267-366): events, header, the off hint.
- `crates/app/src/app.rs`: grep `GhostsEvent::`, read that match only.
- `crates/core/src/settings.rs` (L196-216) (`Models`), `crates/core/src/kit.rs` (L71-79) (the Kit's builder and reviewer use the same two values).
- `crates/core/src/ghost/run.rs` (L44-55) (a job's model); `crates/app/src/terminal_area/ghosts.rs` (L145-190) (the director reloads settings on each turn of its loop).
- Pattern: `crates/app/src/e2e/ghosts.rs` (L46-81).
- docs/UI.md "Ghosts panel" (grep the heading).

## Files
- Modify: `crates/app/src/ghosts_panel.rs`, `crates/app/src/app.rs` (the new event arms), `docs/UI.md` (Ghosts panel header).
- Test: `crates/app/src/ghosts_panel.rs`, `crates/app/src/e2e/ghosts.rs`, `crates/core/src/ghost/run.rs`.

## Interfaces
Consumes:
```rust
// app.rs: AppView::change_settings(&mut self, f: impl FnOnce(&mut Settings), window, cx)   (SP-23)
// Models::default().review == "haiku"   (SP-18)
```
Produces (private to the app):
```rust
pub enum GhostsEvent { Close, Settings, Open(String), SetOn(bool), SetBuild(String), SetReview(String) }
fn model_choices(current: &str) -> Vec<String>; // "haiku", "sonnet", "opus", then `current` if it is none of these
```

## Tests
- `a_stored_model_of_the_users_stays_a_choice` (R-G3), in `ghosts_panel.rs`: `model_choices("haiku")` gives `["haiku","sonnet","opus"]`; `model_choices("claude-fable-5")` gives `["haiku","sonnet","opus","claude-fable-5"]`.
- `the_panels_switch_is_the_settings_value` (R-G4), e2e: open a Workspace and the panel, emit `SetOn(true)`; `Settings::load_from(&h.dirs)` and the area's settings both have `ghosts.on == true`; emit `SetOn(false)`; both `false`.
- `a_model_chosen_in_the_panel_is_saved_alone` (R-G3), e2e: fresh settings are build `"sonnet"`, review `"haiku"`; emit `SetReview("opus")`; the file has build `"sonnet"`, review `"opus"`; then `SetBuild("haiku")` gives `"haiku"`, `"opus"`.
- `a_narrow_panel_holds_the_whole_header` (R-G3), e2e: `Harness::sized("ghosts-narrow", 480.0)` (the lone panel is 200 px); the bounds of `ghosts-switch`, `ghosts-build`, `ghosts-review`, `ghosts-close` each lie inside the bounds of `ghosts-panel`.
- `a_model_change_reaches_the_next_step` (R-G3), in `run.rs`: `step_args` for a Review step with `models.review = "haiku"` has `"haiku"` after `"--model"`; change it to `"opus"` and call again: `"opus"`.
- `stop_all_asks_once_and_stops_every_working_ghost` (R-G4), in `crates/app/src/e2e/ghosts.rs`: two Tickets working, one queued: the first press writes no stop request, the second writes one for each of the two, none for the queued one; with none working the button is not drawn.

## Steps
- [ ] Write the first two tests; they fail to compile for want of the events.
- [ ] Add the three events and handle each in `app.rs` through `change_settings`, changing only `ghosts.on`, `models.build` or `models.review`. Check: tests 2 and 3 pass.
- [ ] Header row 1: "Ghosts", a `Switch` (accessibility label "Ghosts"), then the close button at the right. The switch reads `ghosts.on` from the area's settings on each render.
- [ ] Header row 2, right-aligned: two small `Button`s labelled "Build: <model>" and "Review: <model>", each with `dropdown_menu` of `model_choices`, the current one checked; `HIT_TARGET` high; the row is `flex_wrap` with `justify_end`, so at 200 px they stack. Tooltips: "Model that builds and fixes, for Ghosts and the Kit's builder" and "Model that reviews, for Ghosts and the Kit's reviewer". Applies from the next step.
- [ ] Header row 3: the List and Tree buttons at the left; at the right, only while a Ghost works, "Stop all" (decision 012 counts on it, and the app has none today). It asks once in place ("Stop 2 Ghosts?"), then calls `request_stop` for every working Ticket of this Workspace, off the UI thread, as a row's Stop does.
- [ ] With no Workspace settings, row 2 is left out and the switch is disabled.
- [ ] Keep the off hint and its "Settings" button. If the panel does not redraw after a change, notify the area in the event arm.
- [ ] Add `debug_selector`s for the names in test 4, write tests 4 and 5, and update docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- The Settings page: the switch is in its Ghosts section and the models under "Model per job" already; no control is added.
- Stopping: a row's Stop and `kiln ghost stop` stay as they are.
- The top bar button and its working mark (SP-23, SP-04), panel widths (SP-28).

## Stop and report when
Standard.
