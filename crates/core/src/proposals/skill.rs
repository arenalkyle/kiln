//! A proposed Skill: one `SKILL.md`, saved to `skills/<name>/` of a Claude config folder.

use crate::primer::frontmatter_value;

/// A file name that is safe everywhere: `a-z`, `0-9` and `-`, at most 64, no Windows device.
pub(super) fn safe_name(name: &str) -> bool {
    let device = matches!(name, "con" | "prn" | "aux" | "nul")
        || (name.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && name.ends_with(|c: char| c.is_ascii_digit()));
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !device
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The Skill's name from its frontmatter; `Err` lists what the frontmatter lacks.
pub(super) fn parse(text: &str) -> std::result::Result<String, Vec<String>> {
    let mut broken = Vec::new();
    if !text.starts_with("---\n") || !text[4..].contains("\n---") {
        broken.push("a SKILL.md starts with a `---` frontmatter block".to_owned());
    }
    if let Some(why) = risky_frontmatter(text) {
        broken.push(why);
    }
    let name = frontmatter_value(text, "name");
    match &name {
        None => broken.push("the frontmatter has no `name`".to_owned()),
        Some(n) if !safe_name(n) => broken.push(
            "`name` must be at most 64 of `a-z`, `0-9` and `-`, not a device name".to_owned(),
        ),
        Some(_) => {}
    }
    if frontmatter_value(text, "description").is_none() {
        broken.push("the frontmatter has no `description`".to_owned());
    }
    match name {
        Some(name) if broken.is_empty() => Ok(name),
        _ => Err(broken),
    }
}

/// Why the frontmatter may run or grant something without asking. YAML spells a key in many
/// ways (quotes, escapes, `{...}`), so every unindented line must be a plain `key:`.
fn risky_frontmatter(text: &str) -> Option<String> {
    let mut first = true;
    for line in text.lines().skip(1) {
        if line.trim_end() == "---" {
            break;
        }
        let bare = line.trim_start();
        if bare.is_empty() || bare.starts_with('#') {
            continue;
        }
        let indented = bare.len() < line.len();
        if !first && (indented || line == "-" || line.starts_with("- ")) {
            continue;
        }
        first = false;
        let key = line
            .split_once(':')
            .filter(|(_, rest)| rest.is_empty() || rest.starts_with([' ', '\t']))
            .map(|(key, _)| key)
            .filter(|key| {
                !key.is_empty()
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            });
        let Some(key) = key else {
            return Some("each frontmatter line must be a plain `key: value`".to_owned());
        };
        if ["hooks", "allowed-tools"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            return Some(format!(
                "the frontmatter has `{key}`, which runs or allows things without asking"
            ));
        }
    }
    None
}

/// `text` with the frontmatter's `name` line saying `name`.
pub(super) fn renamed(text: &str, name: &str) -> String {
    let mut done = false;
    text.split_inclusive('\n')
        .map(|line| {
            if !done && line.starts_with("name:") {
                done = true;
                format!("name: {name}\n")
            } else {
                line.to_owned()
            }
        })
        .collect()
}
