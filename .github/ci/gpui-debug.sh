#!/usr/bin/env bash
# CI-only experiment: patch gpui + gpui_platform_linux with eprintln tracing and run the
# multi-frame hello example under Xvfb. Run from spike/. Leaves Cargo.toml modified (CI only).
set -x
cargo fetch
R=$(ls -d ~/.cargo/registry/src/*/ | head -1)
rm -rf /tmp/gpl /tmp/gpui
cp -r "${R}gpui_platform_linux-0.3.0" /tmp/gpl
cp -r "${R}gpui-0.3.0" /tmp/gpui
python3 - <<'EOP'
f = '/tmp/gpl/src/linux/x11/client.rs'
s = open(f).read()
a = "let is_visible = window_ref.visibility().is_visible();"
assert a in s
s = s.replace(a, a + ' eprintln!("DBG update_refresh_loop visible={} state={}", is_visible, match &window_ref.refresh_state { None => "none", Some(RefreshState::Hidden { .. }) => "hidden", _ => "periodic" });', 1)
a = "                            window.refresh(RequestFrameOptions {\n                                require_presentation: false,"
assert a in s
s = s.replace(a, '                            eprintln!("DBG timer refresh");\n' + a, 1)
a = "                if let Some(window) = window {\n                    window.refresh(RequestFrameOptions {\n                        require_presentation: true,"
assert a in s
s = s.replace(a, '                eprintln!("DBG expose refresh mapped={}", window.is_some());\n' + a, 1)
a = "                match xcb_connection.poll_for_event() {
                    Ok(Some(event)) => {"
assert a in s
s = s.replace(a, a + '
                        eprintln!("DBG x11 event {:?}", std::mem::discriminant(&event)); eprintln!("DBG ev {}", format!("{:?}", event).chars().take(60).collect::<String>());', 1)
a = "    pub fn process_x11_events("
assert a in s
s = s.replace(a, '    pub fn process_x11_events_dbg_marker(&self) {}
' + a, 1)
open(f, 'w').write(s)

f = '/tmp/gpui/src/window.rs'
s = open(f).read()
a = "                let should_draw = invalidator.is_dirty() || force_render;"
assert a in s
s = s.replace(a, a + '\n                eprintln!("DBG frame req: should_draw={} dirty={} presentreq={} active={}", should_draw, invalidator.is_dirty(), request_frame_options.require_presentation, active.get());', 1)
a = "                if has_frame_demand && frame_pacer.should_defer(now, min_frame_interval) {"
assert a in s
s = s.replace(a, a + '\n                    eprintln!("DBG deferred interval={:?}", min_frame_interval);', 1)
open(f, 'w').write(s)
EOP
grep -c DBG /tmp/gpl/src/linux/x11/client.rs /tmp/gpui/src/window.rs
{
  echo
  echo '[patch.crates-io]'
  echo 'gpui_platform_linux = { path = "/tmp/gpl" }'
  echo 'gpui = { path = "/tmp/gpui" }'
} >> Cargo.toml
cargo build --example hello 2>&1 | tail -3
set +x
HELLO_ANIM=1 timeout 60 xvfb-run -a -s "-screen 0 1280x1024x24" ./target/debug/examples/hello > /tmp/out.txt 2>&1
sort /tmp/out.txt | uniq -c | sort -rn | head -30
