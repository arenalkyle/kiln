use super::*;

/// The window a drag comes from, as far as other windows' positions need it.
#[derive(Clone, Copy)]
pub struct DragSource {
    pub window: WindowId,
    /// The pointer in screen units; `None` where the platform does not tell window positions.
    pub screen: Option<Point<f32>>,
}

/// What the hub tells other views after a poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaEvent {
    /// "Don't show this again" on a warning: the app writes it to the Settings.
    HideWarnings(crate::hide_form::Hide),
    /// The set or state of Sessions changed ([`TerminalArea::sessions`]).
    SessionsChanged,
    /// Ticket files changed on disk and the index caught up.
    TicketsChanged,
    /// A header chip asked to open this Ticket's detail in the sidebar.
    OpenTicket(String),
    /// A card's evidence asked for the diff sidebar.
    ShowDiff,
    /// The plan marker was clicked: the Plan panel opens or closes.
    TogglePlan,
    /// Quitting is asked about, which shows above the terminals.
    AskingToQuit,
    /// The shortcut asked for the Session bar of this window.
    FocusSessionBar(WindowId),
    OpenStartBox(WindowId),
    /// A Claude start waits for an account: Settings is to offer Add account.
    AddAccount,
    /// The first account's sign-out failed: it is on the list again, and why.
    FirstAccountBack(String),
    /// The usage lines have new numbers.
    UsageRead,
    /// Open the card panel on the inbox.
    ShowInbox,
    /// Open the card panel on this card.
    ShowCard(String),
    /// Open the card panel on the card of this Session.
    ShowSessionCard(String),
    /// The start box pinned a folder or started in one: Settings is to be written.
    Folders(FolderChange),
    StatusBarText(u32),
    BarChoice(MenuEntry),
}

pub use crate::terminal_header::DocTarget;

/// The Working Doc owner of a Session binding (`None` for Scratch).
pub fn doc_target(binding: &Binding) -> Option<DocTarget> {
    match binding {
        Binding::Ticket(id) => Some(DocTarget::Ticket(id.clone())),
        Binding::External { id, .. } => Some(DocTarget::External(id.clone())),
        Binding::Scratch => None,
    }
}

/// Counts for tests and `--smoke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaSummary {
    /// Panes in the main window.
    pub panes: usize,
    /// Terminals in all windows.
    pub terminals: usize,
    pub alive: usize,
    /// Model windows: the main one plus detached ones.
    pub windows: usize,
}
