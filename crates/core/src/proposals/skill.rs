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
