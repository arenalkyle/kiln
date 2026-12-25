//! The Kit: the small Claude Code plugin Kiln passes with `--plugin-dir` to the Sessions it
//! starts (`docs/FORMATS.md`, "The Kit"). Its files are built into Kiln and written to
//! `<data>/kit/<version>/`; a copy in `<workspace>/.kiln/kit/` of an agent file wins (ADR-0025).
//! Nothing is installed into the user's Claude setup. The `ghost` skill is not part of it: a
//! Ghost's step appends that text itself ([`crate::ghost`]).

use std::collections::BTreeMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cards::{CardKind, CardStore};
use crate::dirs::Dirs;
use crate::error::Result;
use crate::primer::frontmatter_value;
use crate::settings::{Models, Settings, write_atomic};

const MANIFEST: &str = ".claude-plugin/plugin.json";
const STATE_VERSION: u64 = 1;
const CARD_TYPE: &str = "kit_override";
const AGENT_DEPTH: usize = 4;

/// The manifest, then the agents, as the build holds them.
pub const FILES: [(&str, &str); 5] = [
    (MANIFEST, include_str!("../kit/.claude-plugin/plugin.json")),
    ("agents/finder.md", include_str!("../kit/agents/finder.md")),
    ("agents/runner.md", include_str!("../kit/agents/runner.md")),
    (
        "agents/builder.md",
        include_str!("../kit/agents/builder.md"),
    ),
    (
        "agents/reviewer.md",
        include_str!("../kit/agents/reviewer.md"),
    ),
];

/// A Kit written to disk, ready for `--plugin-dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kit {
    pub dir: PathBuf,
    /// The name to call each agent by, in the order of [`FILES`]: `kiln:<name>`, or `<name>`
    /// where the user or the project has an agent of that name, which then wins.
    pub agents: Vec<String>,
    /// Broken copies in the Workspace; Kiln's own file is used for each.
    pub problems: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    version: u64,
    /// Per Workspace and file: Kiln's own text when the user's copy was last compared with it.
    bases: BTreeMap<String, BTreeMap<String, String>>,
}

/// What [`write`] needs to know about the Session.
pub struct KitFor<'a> {
    /// The Workspace root.
    pub root: &'a Path,
    /// The Workspace as cards name it.
    pub workspace: &'a str,
    /// The config folder of the Claude account the Session runs in.
    pub claude_dir: Option<&'a Path>,
    pub cwd: &'a Path,
    pub home: Option<&'a Path>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    Yours,
    Project,
    Kiln,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentUse {
    pub name: &'static str,
    pub whose: Whose,
    pub path: Option<PathBuf>,
}

pub fn agents_in_use(of: &KitFor<'_>) -> Vec<AgentUse> {
    let taken = taken_names(of);
    FILES
        .iter()
        .filter_map(|(file, _)| Some((*file, agent_of(file)?)))
        .map(|(file, name)| {
            if let Some((_, whose, path)) = taken.iter().find(|(t, ..)| t == name) {
                return AgentUse {
                    name,
                    whose: *whose,
                    path: Some(path.clone()),
                };
            }
            let copied = matches!(user_copy(of.root, file, name), Ok(Some(_)));
            let path = copied.then(|| {
                let kit = of.root.join(".kiln").join("kit");
                kit.join("agents").join(format!("{name}.md"))
            });
            AgentUse {
                name,
                whose: Whose::Kiln,
                path,
            }
        })
        .collect()
}

fn agent_of(file: &str) -> Option<&str> {
    file.strip_prefix("agents/")?.strip_suffix(".md")
}

fn model_of<'a>(models: &'a Models, agent: &str) -> Option<&'a str> {
    match agent {
        "finder" => Some(&models.search),
        "runner" => Some(&models.run),
        "builder" => Some(&models.build),
        "reviewer" => Some(&models.review),
        _ => None,
    }
}

fn with_model(text: &str, model: &str) -> String {
    let mut fences = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let bare = line.trim_end_matches(['\r', '\n']);
            if bare == "---" {
                fences += 1;
            }
            match bare.strip_prefix("model:") {
                Some(_) if fences == 1 => format!("model: {model}{}", &line[bare.len()..]),
                _ => line.to_owned(),
            }
        })
        .collect()
}

fn agent_names(dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                agent_names(&path, depth - 1, out);
            }
        } else if path.extension().is_some_and(|e| e == "md")
            && let Ok(text) = fs::read_to_string(&path)
            && let Some(name) = frontmatter_value(&text, "name")
        {
            out.push((name, path));
        }
    }
}

/// The names of the agents the user (in `claude_dir`) and the project around `cwd` have.
fn taken_names(of: &KitFor<'_>) -> Vec<(String, Whose, PathBuf)> {
    let mut project = Vec::new();
    for dir in of.cwd.ancestors() {
        if Some(dir) == of.home {
            break;
        }
        agent_names(
            &dir.join(".claude").join("agents"),
            AGENT_DEPTH,
            &mut project,
        );
        if dir.join(".git").exists() {
            break;
        }
    }
    let mut yours = Vec::new();
    if let Some(dir) = of.claude_dir {
        agent_names(&dir.join("agents"), AGENT_DEPTH, &mut yours);
    }
    let project = project.into_iter().map(|(n, p)| (n, Whose::Project, p));
    let yours = yours.into_iter().map(|(n, p)| (n, Whose::Yours, p));
    project.chain(yours).collect()
}

fn check_agent(text: &str, name: &str) -> std::result::Result<(), &'static str> {
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
    if lines.next().map(str::trim_end) != Some("---") || !lines.any(|l| l.trim_end() == "---") {
        return Err("it has no frontmatter between `---` lines");
    }
    if frontmatter_value(text, "name").as_deref() != Some(name) {
        return Err("its `name:` is not the file's name");
    }
    if frontmatter_value(text, "description").is_none() {
        return Err("it has no `description:`");
    }
    Ok(())
}

/// The user's copy of `file`, `None` when there is none.
fn user_copy(root: &Path, file: &str, name: &str) -> std::result::Result<Option<String>, String> {
    let path = root.join(".kiln").join("kit").join(file);
    let broken = |why: &str| format!(".kiln/kit/{file} is not used, {why}");
    match fs::read_to_string(&path) {
        Ok(text) => check_agent(&text, name)
            .map(|()| Some(text))
            .map_err(broken),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(broken(&e.to_string())),
    }
}

/// Raises a card for each copy whose original in Kiln changed since the last Session.
fn compare(dirs: &Dirs, of: &KitFor<'_>, copies: &[(&str, &str, String)]) -> Result<()> {
    if copies.is_empty() {
        return Ok(());
    }
    let path = dirs.data_dir().join("kit").join("overrides.json");
    let mut state: State = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if state.version > STATE_VERSION {
        return Ok(());
    }
    state.version = STATE_VERSION;
    let seen = state.bases.entry(of.workspace.to_owned()).or_default();
    let mut changed = false;
    for (file, own, copy) in copies {
        let before = seen.get(*file);
        if before.is_some_and(|b| b == own) {
            continue;
        }
        if before.is_some() {
            raise(dirs, of.workspace, file, own, copy)?;
        }
        seen.insert((*file).to_owned(), (*own).to_owned());
        changed = true;
    }
    if changed {
        write_atomic(
            &path,
            &serde_json::to_vec_pretty(&state).unwrap_or_default(),
        )?;
    }
    Ok(())
}

fn raise(dirs: &Dirs, workspace: &str, file: &str, own: &str, copy: &str) -> Result<()> {
    let store = CardStore::new(dirs.cards_file());
    let meta: Value = json!({"type": CARD_TYPE, "file": file, "base": own});
    if store
        .load()?
        .open()
        .any(|c| c.workspace == workspace && c.meta == meta)
    {
        return Ok(());
    }
    let title = format!("Kiln changed {file}, which you have a copy of");
    let mut card = crate::cards::Card::new(CardKind::Info, title, workspace);
    card.body_md = format!(
        "Your copy in `.kiln/kit/{file}` is still the one used. Take over what you want from \
         Kiln's new file, or delete your copy.\n\n## Kiln's file now\n\n````markdown\n{}\n````\n\n\
         ## Your copy\n\n````markdown\n{}\n````\n",
        own.trim_end(),
        copy.trim_end()
    );
    card.meta = meta;
    store.append_created(&card)
}

pub(crate) fn built_version() -> String {
    let all: String = FILES
        .iter()
        .flat_map(|(name, text)| [*name, *text])
        .collect();
    let hash = crate::proposals::sha(all.as_bytes());
    format!("{}-{}", env!("CARGO_PKG_VERSION"), &hash[..12])
}

/// Writes the Kit for a Session and says where it is.
pub fn write(dirs: &Dirs, settings: &Settings, of: &KitFor<'_>) -> Result<Kit> {
    let taken = taken_names(of);
    let mut files = Vec::new();
    let mut agents = Vec::new();
    let mut problems = Vec::new();
    let mut copies = Vec::new();
    let mut as_built = true;
    for (file, own) in FILES {
        let Some(name) = agent_of(file) else {
            files.push((file, own.to_owned()));
            continue;
        };
        let copy = user_copy(of.root, file, name).unwrap_or_else(|problem| {
            problems.push(problem);
            None
        });
        if let Some(copy) = &copy {
            copies.push((file, own, copy.clone()));
        }
        if taken.iter().any(|(t, ..)| t == name) {
            agents.push(name.to_owned());
            as_built = false;
            continue;
        }
        agents.push(format!("kiln:{name}"));
        let text = copy.unwrap_or_else(|| match model_of(&settings.models, name) {
            Some(model) => with_model(own, model),
            None => own.to_owned(),
        });
        as_built &= text == own;
        files.push((file, text));
    }
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    if !as_built {
        let mut hasher = std::hash::DefaultHasher::new();
        files.hash(&mut hasher);
        version = format!("{version}-{:016x}", hasher.finish());
    }
    let dir = dirs.data_dir().join("kit").join(version);
    for (file, text) in &files {
        let path = dir.join(file);
        if fs::read_to_string(&path).ok().as_ref() != Some(text) {
            write_atomic(&path, text.as_bytes())?;
        }
    }
    if let Err(e) = compare(dirs, of, &copies) {
        problems.push(format!("the Kit's copies could not be compared: {e}"));
    }
    Ok(Kit {
        dir,
        agents,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        _tmp: tempfile::TempDir,
        dirs: Dirs,
        root: PathBuf,
        claude: PathBuf,
        repo: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let at = |n: &str| tmp.path().join(n);
            fs::create_dir_all(at("repo").join(".git")).unwrap();
            Self {
                dirs: Dirs::new(at("config"), at("data")),
                root: at("ws"),
                claude: at("claude"),
                repo: at("repo"),
                _tmp: tmp,
            }
        }

        fn kit(&self, settings: &Settings) -> Kit {
            let of = KitFor {
                root: &self.root,
                workspace: "ws",
                claude_dir: Some(&self.claude),
                cwd: &self.repo,
                home: None,
            };
            write(&self.dirs, settings, &of).unwrap()
        }

        fn uses(&self) -> Vec<AgentUse> {
            agents_in_use(&KitFor {
                root: &self.root,
                workspace: "ws",
                claude_dir: Some(&self.claude),
                cwd: &self.repo,
                home: None,
            })
        }

        fn put(&self, path: &Path, text: &str) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn copy_path(&self) -> PathBuf {
            self.root.join(".kiln").join("kit").join("agents/finder.md")
        }

        fn cards(&self) -> usize {
            CardStore::new(self.dirs.cards_file())
                .load()
                .unwrap()
                .open()
                .count()
        }
    }

    const COPY: &str = "---\nname: finder\ndescription: Mine.\nmodel: opus\n---\nMy rules.\n";

    fn read(kit: &Kit, file: &str) -> String {
        fs::read_to_string(kit.dir.join(file)).unwrap()
    }

    #[test]
    fn the_written_kit_is_what_the_build_holds() {
        let env = Env::new();
        let kit = env.kit(&Settings::default());
        assert!(kit.dir.ends_with(env!("CARGO_PKG_VERSION")));
        for (file, own) in FILES {
            assert_eq!(read(&kit, file).as_bytes(), own.as_bytes(), "{file}");
        }
        assert_eq!(
            kit.agents,
            [
                "kiln:finder",
                "kiln:runner",
                "kiln:builder",
                "kiln:reviewer"
            ]
        );
        assert!(kit.problems.is_empty());
    }

    #[test]
    fn the_models_of_settings_go_into_their_agents() {
        let env = Env::new();
        let mut settings = Settings::default();
        settings.models.search = "s1".into();
        settings.models.run = "r1".into();
        settings.models.build = "b1".into();
        settings.models.review = "v1".into();
        let kit = env.kit(&settings);
        for (file, model) in [
            ("finder", "s1"),
            ("runner", "r1"),
            ("builder", "b1"),
            ("reviewer", "v1"),
        ] {
            let text = read(&kit, &format!("agents/{file}.md"));
            assert!(text.contains(&format!("model: {model}")), "{text}");
        }
        assert_ne!(kit.dir, env.kit(&Settings::default()).dir);
    }

    #[test]
    fn a_copy_wins_over_kilns_file_and_the_models() {
        let env = Env::new();
        env.put(&env.copy_path(), COPY);
        let kit = env.kit(&Settings::default());
        assert_eq!(read(&kit, "agents/finder.md"), COPY);
        assert_eq!(read(&kit, "agents/runner.md"), FILES[2].1);
    }

    #[test]
    fn an_agent_of_the_user_or_project_wins_over_a_copy() {
        let env = Env::new();
        env.put(&env.copy_path(), COPY);
        env.put(&env.claude.join("agents/sub/f.md"), COPY);
        env.put(
            &env.repo.join(".claude/agents/r.md"),
            "---\nname: runner\ndescription: d\n---\n",
        );
        let kit = env.kit(&Settings::default());
        assert_eq!(kit.agents[..2], ["finder", "runner"]);
        assert!(!kit.dir.join("agents/finder.md").exists());
        assert!(!kit.dir.join("agents/runner.md").exists());
        assert!(kit.dir.join("agents/builder.md").exists());
    }

    fn agent(name: &str) -> String {
        format!("---\nname: {name}\ndescription: d\n---\n")
    }

    fn used(name: &'static str, whose: Whose, path: Option<PathBuf>) -> AgentUse {
        AgentUse { name, whose, path }
    }

    #[test]
    fn each_agent_says_whose_is_used() {
        let env = Env::new();
        let builder = env.claude.join("agents").join("b.md");
        let reviewer = env.repo.join(".claude").join("agents").join("r.md");
        env.put(&builder, &agent("builder"));
        env.put(&reviewer, &agent("reviewer"));
        assert_eq!(
            env.uses(),
            [
                used("finder", Whose::Kiln, None),
                used("runner", Whose::Kiln, None),
                used("builder", Whose::Yours, Some(builder)),
                used("reviewer", Whose::Project, Some(reviewer)),
            ]
        );
    }

    #[test]
    fn the_projects_agent_wins_over_yours() {
        let env = Env::new();
        let yours = env.claude.join("agents").join("builder.md");
        let projects = env.repo.join(".claude").join("agents").join("builder.md");
        env.put(&yours, &agent("builder"));
        env.put(&projects, &agent("builder"));
        assert_eq!(
            env.uses().get(2),
            Some(&used("builder", Whose::Project, Some(projects)))
        );
    }

    #[test]
    fn a_workspace_copy_is_kilns_with_its_path() {
        let env = Env::new();
        env.put(&env.copy_path(), COPY);
        assert_eq!(
            env.uses().first(),
            Some(&used("finder", Whose::Kiln, Some(env.copy_path())))
        );
    }

    #[test]
    fn a_broken_copy_is_reported_and_kilns_own_is_used() {
        let env = Env::new();
        for text in ["no frontmatter", "---\nname: other\ndescription: d\n---\n"] {
            env.put(&env.copy_path(), text);
            let kit = env.kit(&Settings::default());
            assert_eq!(read(&kit, "agents/finder.md"), FILES[1].1);
            assert!(kit.problems[0].contains("agents/finder.md"));
        }
    }

    #[test]
    fn an_update_keeps_the_copy_and_raises_one_card() {
        let env = Env::new();
        env.put(&env.copy_path(), COPY);
        env.kit(&Settings::default());
        env.kit(&Settings::default());
        assert_eq!(env.cards(), 0);

        let path = env.dirs.data_dir().join("kit/overrides.json");
        let mut state: State = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        state
            .bases
            .get_mut("ws")
            .unwrap()
            .insert("agents/finder.md".into(), "an older Kiln's file".into());
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();

        let kit = env.kit(&Settings::default());
        env.kit(&Settings::default());
        assert_eq!(env.cards(), 1);
        assert_eq!(read(&kit, "agents/finder.md"), COPY);
        assert_eq!(fs::read_to_string(env.copy_path()).unwrap(), COPY);
        let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
        let body = &log.open().next().unwrap().body_md;
        assert!(body.contains("My rules.") && body.contains("Search first"));
    }
}
