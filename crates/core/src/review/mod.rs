//! Review (9.1): a manual run of Codex CLI or Copilot CLI over a Session's or a Ticket's diff, in
//! a background terminal, with a fixed prompt and a JSON findings schema. Findings become Decision
//! cards. Formats: `docs/FORMATS.md` ("Findings schema v1", "Review log", "Reviewer commands").

pub mod cards;
pub mod command;
pub mod deliver;
pub mod exec;
pub mod extract;
pub mod fake;
pub mod prompt;
pub mod run;
pub mod schema;
pub mod store;

pub use run::{
    Env, Launcher, Outcome, Request, range_request, review, session_request, ticket_requests,
};
pub use store::{ReviewStore, Run, Scope, Started, Status};
