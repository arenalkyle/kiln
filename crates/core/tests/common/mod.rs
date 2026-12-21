#![allow(dead_code, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use kiln_core::{Dirs, Workspace};
use tempfile::TempDir;

pub struct Env {
    pub _tmp: TempDir,
    pub ws: Workspace,
    pub dirs: Dirs,
}

impl Env {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        Self {
            _tmp: tmp,
            ws,
            dirs,
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.ws.tickets_dir().join(name)
    }

    pub fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }
}

/// A minimal Ticket file. `extra` is inserted before the closing fence.
pub fn ticket_text(id: &str, state: &str, created: &str, extra: &str) -> String {
    format!(
        "---\nid: {id}\ntitle: Ticket {id}\nstate: {state}\nlabels: []\nblocks: []\nparent: null\n\
         discovered_from: []\ncreated: {created}\nupdated: {created}\n{extra}---\nBody of {id}\n"
    )
}
