//! Where a Ghost stands with one Ticket, and how what happens changes it. Nothing here does
//! anything: [`super::director`] does.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

const LEFT_UNCOMMITTED: &str = "The user worked in this worktree and left changes that are not \
                                committed. Commit those that belong to the task.";

/// What the user sees of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Investigating,
    Implementing,
    Testing,
    Reviewing,
    Fixing,
    PrOpen,
    Merged,
    Waiting,
    Failed,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Investigating => "investigating",
            Self::Implementing => "implementing",
            Self::Testing => "testing",
            Self::Reviewing => "reviewing",
            Self::Fixing => "fixing",
            Self::PrOpen => "pr_open",
            Self::Merged => "merged",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Investigating => "Investigating",
            Self::Implementing => "Implementing",
            Self::Testing => "Testing",
            Self::Reviewing => "Reviewing",
            Self::Fixing => "Fixing",
            Self::PrOpen => "PR open",
            Self::Merged => "Merged",
            Self::Waiting => "Waiting for you",
            Self::Failed => "Failed",
        }
    }
}

/// The step a run does next, or is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Todo {
    Build,
    Check,
    Review,
    Fix,
    /// The work is checked and reviewed; a pull request comes next.
    OpenPr,
    Watch,
}

impl Todo {
    /// Whether the step starts Claude, so that the 5-hour limit applies.
    pub fn uses_claude(self) -> bool {
        matches!(self, Self::Build | Self::Review | Self::Fix)
    }

    /// Whether a process of this run is started for it.
    pub fn is_step(self) -> bool {
        self.uses_claude() || self == Self::Check
    }
}

/// What the next step of a conversation is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub text: String,
    #[serde(default)]
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub ticket: String,
    /// The canonical key of the Workspace the run belongs to; empty in older state files.
    #[serde(default)]
    pub workspace: String,
    pub todo: Todo,
    /// A process was started for `todo` and has not been heard from.
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub stopped: bool,
    /// The director saw that the user took the Ticket over, and has not yet seen it given back.
    #[serde(default)]
    pub taken: bool,
    #[serde(default)]
    pub failed: bool,
    /// Open cards that hold the run.
    #[serde(default)]
    pub cards: Vec<String>,
    /// How often its process was found gone.
    #[serde(default)]
    pub lost: u32,
    /// The round of fixing, from 1.
    #[serde(default)]
    pub round: u32,
    #[serde(default)]
    pub too_many_rounds: bool,
    /// The builder's conversation; `None` until Claude ran.
    #[serde(default)]
    pub conversation: Option<String>,
    /// The conversation of the step under way, before it is known that Claude ran in it.
    #[serde(default)]
    pub launching: Option<String>,
    /// The conversation of the review under way.
    #[serde(default)]
    pub review: Option<String>,
    #[serde(default)]
    pub pending: Option<Pending>,
    /// What the checks or the review found, for the fixing step.
    #[serde(default)]
    pub failures: Option<String>,
    /// The Session of the step under way or last done.
    #[serde(default)]
    pub session: Option<String>,
    /// The builder said it changes code.
    #[serde(default)]
    pub implementing: bool,
    /// The step's tokens when the builder said so.
    #[serde(default)]
    pub mark: Option<u64>,
    /// About how many tokens each stage used, by [`Stage::name`].
    #[serde(default)]
    pub tokens: BTreeMap<String, u64>,
    #[serde(default)]
    pub worktree: PathBuf,
    #[serde(default)]
    pub repo: PathBuf,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// The pull request's address.
    #[serde(default)]
    pub pr: Option<String>,
    #[serde(default)]
    pub merged: bool,
    /// The commit the last clean review looked at.
    #[serde(default)]
    pub reviewed: String,
    /// The commit Kiln last pushed.
    #[serde(default)]
    pub head: String,
    /// The pull request's repository (`owner/name`) and number.
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub number: u64,
    /// The branch the pull request goes into.
    #[serde(default)]
    pub target: String,
    /// The Ticket whose branch this one started from, until that one is merged.
    #[serde(default)]
    pub below: Option<String>,
    /// The parent Ticket whose sub-Tickets share one branch.
    #[serde(default)]
    pub group: Option<String>,
    /// The Ticket whose pull request holds this one's commits.
    #[serde(default)]
    pub with: Option<String>,
    /// When `head` was pushed and when GitHub was last asked, in Unix seconds.
    #[serde(default)]
    pub pushed_at: i64,
    #[serde(default)]
    pub asked_at: i64,
    /// Every check of `head` has ended.
    #[serde(default)]
    pub settled: bool,
    /// The open pull request card.
    #[serde(default)]
    pub pr_card: Option<String>,
    #[serde(default)]
    pub hook_change: Option<String>,
    #[serde(default)]
    pub problems: Vec<String>,
}

/// How a step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Built {
        title: String,
        body: String,
    },
    Fixed,
    /// The open findings as text; `None` for a clean review.
    Reviewed(Option<String>),
    /// What failed; `None` when all checks passed.
    Checked(Option<String>),
    /// Cards hold the run; their answers resume it.
    Cards(Vec<String>),
    TooManyRounds(String),
    Stopped,
}

/// What the user's answers to a run's cards mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Go(Pending),
    GiveUp,
}

impl Run {
    pub fn new(ticket: &str) -> Self {
        Self {
            ticket: ticket.to_owned(),
            workspace: String::new(),
            todo: Todo::Build,
            running: false,
            stopped: false,
            taken: false,
            failed: false,
            cards: Vec::new(),
            lost: 0,
            round: 0,
            too_many_rounds: false,
            conversation: None,
            launching: None,
            review: None,
            pending: None,
            failures: None,
            session: None,
            implementing: false,
            mark: None,
            tokens: BTreeMap::new(),
            worktree: PathBuf::new(),
            repo: PathBuf::new(),
            account: None,
            base: String::new(),
            task: String::new(),
            title: String::new(),
            body: String::new(),
            pr: None,
            merged: false,
            reviewed: String::new(),
            head: String::new(),
            slug: String::new(),
            number: 0,
            target: String::new(),
            below: None,
            group: None,
            with: None,
            pushed_at: 0,
            asked_at: 0,
            settled: false,
            pr_card: None,
            hook_change: None,
            problems: Vec::new(),
        }
    }

    /// The stage of the work itself, without whether it waits or failed.
    pub fn work_stage(&self) -> Stage {
        match self.todo {
            Todo::Build if self.implementing => Stage::Implementing,
            Todo::Build => Stage::Investigating,
            Todo::Check => Stage::Testing,
            Todo::Review | Todo::OpenPr => Stage::Reviewing,
            Todo::Fix => Stage::Fixing,
            Todo::Watch if self.merged => Stage::Merged,
            Todo::Watch => Stage::PrOpen,
        }
    }

    pub fn stage(&self) -> Stage {
        if self.failed {
            Stage::Failed
        } else if !self.cards.is_empty() {
            Stage::Waiting
        } else {
            self.work_stage()
        }
    }

    /// Whether a step of the run may be started, limits aside.
    pub fn is_due(&self) -> bool {
        !self.running
            && !self.stopped
            && !self.failed
            && self.cards.is_empty()
            && self.todo.is_step()
    }

    /// Sends the run back to Fixing, also from an open pull request.
    pub fn fix(&mut self, failures: String) {
        self.round += 1;
        self.failures = Some(failures);
        self.pending = None;
        self.todo = Todo::Fix;
    }

    pub fn ended(&mut self, ended: Ended) {
        self.running = false;
        match ended {
            Ended::Built { title, body } => {
                self.title = title;
                self.body = body;
                self.pending = None;
                self.todo = Todo::Check;
            }
            Ended::Fixed => {
                self.pending = None;
                self.failures = None;
                self.todo = Todo::Check;
            }
            Ended::Checked(None) => {
                self.review = None;
                self.todo = Todo::Review;
            }
            Ended::Reviewed(None) => {
                self.pending = None;
                self.todo = Todo::OpenPr;
            }
            Ended::Checked(Some(f)) | Ended::Reviewed(Some(f)) => self.fix(f),
            Ended::Cards(cards) => {
                self.pending = None;
                self.cards = cards;
            }
            Ended::TooManyRounds(card) => {
                self.too_many_rounds = true;
                self.cards = vec![card];
            }
            // The step is done again when the run may go on.
            Ended::Stopped => {}
        }
    }

    pub fn answered(&mut self, answer: Answer) {
        self.cards.clear();
        match answer {
            Answer::Go(pending) => {
                if std::mem::take(&mut self.too_many_rounds) {
                    self.round = 1;
                }
                self.lost = 0;
                self.pending = Some(pending);
            }
            Answer::GiveUp => self.failed = true,
        }
    }

    /// The user gives the Ticket back after working in its worktree: `head` is the commit checked
    /// out there and `uncommitted` whether changes are left. What was checked or reviewed before
    /// is checked again if it changed.
    pub fn given_back(&mut self, head: &str, uncommitted: bool) {
        self.lost = 0;
        if self.failed || self.merged {
            return;
        }
        // A fresh review, in any case.
        self.review = None;
        match self.todo {
            // The builder's next step sees the changes itself.
            Todo::Build | Todo::Fix => {}
            _ if uncommitted => {
                self.round = self.round.max(1);
                self.failures = Some(LEFT_UNCOMMITTED.to_owned());
                self.pending = None;
                self.settled = false;
                self.todo = Todo::Fix;
            }
            Todo::Check => {}
            Todo::Review => self.todo = Todo::Check,
            Todo::OpenPr if head != self.reviewed => self.todo = Todo::Check,
            Todo::Watch if head != self.head => {
                self.settled = false;
                self.todo = Todo::Check;
            }
            Todo::OpenPr | Todo::Watch => {}
        }
    }

    /// The process is gone without a word. `false` when it was resumed once already.
    pub fn lost(&mut self) -> bool {
        self.running = false;
        self.lost += 1;
        self.lost < 2
    }

    /// The builder reported that it changes code, having used `tokens` in this step.
    pub fn now_implementing(&mut self, tokens: u64) {
        if self.todo == Todo::Build && !self.implementing {
            self.implementing = true;
            self.mark = Some(tokens);
        }
    }

    /// Books what the step's Session used in all, and returns the split by stage.
    pub fn count(&mut self, stage: Stage, total: u64) -> BTreeMap<String, u64> {
        let mut split = BTreeMap::new();
        match self.mark.take() {
            Some(mark) => {
                let mark = mark.min(total);
                split.insert(Stage::Investigating.name().to_owned(), mark);
                split.insert(Stage::Implementing.name().to_owned(), total - mark);
            }
            None => {
                split.insert(stage.name().to_owned(), total);
            }
        }
        for (name, n) in &split {
            *self.tokens.entry(name.clone()).or_default() += n;
        }
        split
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go() -> Answer {
        Answer::Go(Pending {
            text: "Try again.".into(),
            allow: Vec::new(),
        })
    }

    #[test]
    fn every_change_of_stage() {
        let mut run = Run::new("T-1");
        assert_eq!(run.stage(), Stage::Investigating);
        run.now_implementing(10);
        assert_eq!(run.stage(), Stage::Implementing);
        run.ended(Ended::Built {
            title: "t".into(),
            body: "b".into(),
        });
        assert_eq!(run.stage(), Stage::Testing);
        run.ended(Ended::Checked(Some("test failed".into())));
        assert_eq!((run.stage(), run.round), (Stage::Fixing, 1));
        run.ended(Ended::Fixed);
        assert_eq!(run.stage(), Stage::Testing);
        run.ended(Ended::Checked(None));
        assert_eq!(run.stage(), Stage::Reviewing);
        run.ended(Ended::Reviewed(Some("a bug".into())));
        assert_eq!((run.stage(), run.round), (Stage::Fixing, 2));
        run.ended(Ended::TooManyRounds("c".into()));
        assert_eq!(run.stage(), Stage::Waiting);
        run.answered(go());
        assert_eq!((run.stage(), run.round), (Stage::Fixing, 1));
        assert!(run.failures.is_some());
        run.ended(Ended::Fixed);
        run.ended(Ended::Checked(None));
        run.ended(Ended::Reviewed(None));
        assert_eq!((run.todo, run.is_due()), (Todo::OpenPr, false));
        run.todo = Todo::Watch;
        assert_eq!(run.stage(), Stage::PrOpen);
        run.merged = true;
        assert_eq!(run.stage(), Stage::Merged);
        run.ended(Ended::Cards(vec!["c".into()]));
        run.answered(Answer::GiveUp);
        assert_eq!(run.stage(), Stage::Failed);
    }

    #[test]
    fn giving_back_checks_again_what_changed() {
        let after = |todo: Todo, head: &str, uncommitted: bool| {
            let mut run = Run::new("T-1");
            run.todo = todo;
            run.reviewed = "a".into();
            run.head = "a".into();
            run.given_back(head, uncommitted);
            run.todo
        };
        for todo in [Todo::Build, Todo::Fix] {
            assert_eq!(after(todo, "b", true), todo);
        }
        for todo in [Todo::Check, Todo::Review, Todo::OpenPr, Todo::Watch] {
            assert_eq!(after(todo, "a", true), Todo::Fix, "{todo:?}");
        }
        assert_eq!(after(Todo::Check, "b", false), Todo::Check);
        assert_eq!(after(Todo::Review, "a", false), Todo::Check);
        assert_eq!(after(Todo::OpenPr, "a", false), Todo::OpenPr);
        assert_eq!(after(Todo::OpenPr, "b", false), Todo::Check);
        assert_eq!(after(Todo::Watch, "a", false), Todo::Watch);
        assert_eq!(after(Todo::Watch, "b", false), Todo::Check);
    }

    #[test]
    fn a_lost_process_is_resumed_once_in_every_stage() {
        for todo in [Todo::Build, Todo::Check, Todo::Review, Todo::Fix] {
            let mut run = Run::new("T-1");
            run.todo = todo;
            run.running = true;
            assert!(run.lost());
            assert!(run.is_due() && run.todo == todo);
            run.running = true;
            assert!(!run.lost());
        }
    }

    #[test]
    fn tokens_split_where_the_builder_changed_stage() {
        let mut run = Run::new("T-1");
        run.now_implementing(30);
        run.count(Stage::Implementing, 100);
        run.count(Stage::Implementing, 5);
        assert_eq!(run.tokens["investigating"], 30);
        assert_eq!(run.tokens["implementing"], 75);
    }
}
