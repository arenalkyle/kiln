#!/usr/bin/env bash
# CI-only experiment: patch gpui + gpui_platform_linux with eprintln tracing and run the
# multi-frame hello example under Xvfb. Run from spike/. Leaves Cargo.toml modified (CI only).
set -x
cargo fetch
R=$(ls -d ~/.cargo/registry/src/*/ | head -1)
rm -rf /tmp/gpl /tmp/gpui
cp -r "${R}gpui_platform_linux-0.3.0" /tmp/gpl
cp -r "${R}gpui-0.3.0" /tmp/gpui
cat > /tmp/patch.py <<'EOP'
f = '/tmp/gpl/src/linux/x11/client.rs'
s = open(f).read()

def ins_after(s, a, b):
    assert a in s, a
    return s.replace(a, a + b, 1)

def ins_before(s, a, b):
    assert a in s, a
    return s.replace(a, b + a, 1)

s = ins_after(s, "let is_visible = window_ref.visibility().is_visible();",
    ' eprintln!("DBG update_refresh_loop visible={} state={}", is_visible, match &window_ref.refresh_state { None => "none", Some(RefreshState::Hidden { .. }) => "hidden", _ => "periodic" });')
s = ins_before(s, "                            window.refresh(RequestFrameOptions {\n                                require_presentation: false,",
    '                            eprintln!("DBG timer refresh");\n')
s = ins_before(s, "                if let Some(window) = window {\n                    window.refresh(RequestFrameOptions {\n                        require_presentation: true,",
    '                eprintln!("DBG expose refresh mapped={}", window.is_some());\n')
s = ins_after(s, "                match xcb_connection.poll_for_event() {\n                    Ok(Some(event)) => {",
    '\n                        eprintln!("DBG ev {}", format!("{:?}", event).chars().take(80).collect::<String>());')
s = ins_after(s, "    pub fn process_x11_events(\n        &self,\n        xcb_connection: &XCBConnection,\n    ) -> Result<(), EventHandlerError> {",
    '\n        eprintln!("DBG process_x11_events");')
open(f, 'w').write(s)

f = '/tmp/gpui/src/window.rs'
s = open(f).read()
s = ins_after(s, "                let should_draw = invalidator.is_dirty() || force_render;",
    '\n                eprintln!("DBG frame req: should_draw={} dirty={} presentreq={} active={}", should_draw, invalidator.is_dirty(), request_frame_options.require_presentation, active.get());')
s = ins_after(s, "                if has_frame_demand && frame_pacer.should_defer(now, min_frame_interval) {",
    '\n                    eprintln!("DBG deferred interval={:?}", min_frame_interval);')
open(f, 'w').write(s)
EOP
cat >> /tmp/patch.py <<'EOP'
f = '/tmp/gpl/src/linux/display_connection.rs'
s = open(f).read()
a = "    let is_set ="
assert a in s
s = s.replace(a, '    eprintln!("DBG select_backend wayland={:?} x11={:?}", environment.wayland_display, environment.x11_display);\n    ' + a.lstrip(), 1)
open(f, 'w').write(s)

f = '/tmp/gpl/src/linux/x11/client.rs'
s = open(f).read()
a = "        let this = self.0.borrow().this.clone();\n        let xcb_connection = self.0.borrow().xcb_connection.clone();\n"
assert a in s
s = s.replace(a, '        eprintln!("DBG register_sources");\n' + a, 1)
a = "                    move |_readiness, _, _| {\n                        if let Some(client) = this.get_client() {"
assert a in s
s = s.replace(a, "                    move |_readiness, _, _| {\n                        eprintln!(\"DBG x11 fd readable\");\n                        if let Some(client) = this.get_client() {", 1)
a = "        state.common.borrow_mut().after_runnable = None;\n"
assert a in s
s = s.replace(a, '        eprintln!("DBG X11Connection dropped");\n' + a, 1)
a = "        common.borrow_mut().after_runnable = Some(Rc::new(move || {\n"
assert a in s
s = s.replace(a, a + '            eprintln!("DBG after_runnable");\n', 1)
open(f, 'w').write(s)
EOP
python3 /tmp/patch.py || exit 1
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
cut -c1-150 /tmp/out.txt | sort | uniq -c | sort -rn | head -40
