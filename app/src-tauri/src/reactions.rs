//! Emoji reactions on team pictures, one small file per person and picture:
//!   .meta/reactions/<folder>/<picture>.<person>   "<name>\t<emoji> <emoji>"
//! (<folder>/<picture> as in the team gallery, without .jpg; <person> is the
//! slug of the name.) One file per person, so two people reacting at once never
//! edit the same file (no Drive conflict copies). Only emojis from REACTIONS
//! count. Reactions go with the picture: unshare and expiry remove them, and
//! "Unshare all" also removes your reactions on other people's pictures.
use crate::share::{self, Target, META};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// The emojis you can react with, in this order.
pub const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "🔥", "🎉", "😮"];
const DIR: &str = "reactions";

/// One person's reactions on a picture: (person slug, display name, emojis).
pub type Person = (String, String, Vec<&'static str>);

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Reaction {
    pub emoji: String,
    /// Who reacted, by display name.
    pub names: Vec<String>,
    pub mine: bool,
}

/// "<folder>/<picture>" of a team picture → (folder, picture). Rejects
/// anything that could point elsewhere in the drive.
fn split(id: &str) -> Result<(&str, &str), String> {
    let (folder, pic) = id.split_once('/').ok_or("not a team picture")?;
    let ok = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if ok(folder) && ok(pic) && !pic.contains('.') && share::parse_name(&format!("{pic}.jpg")).is_some() {
        Ok((folder, pic))
    } else {
        Err("not a team picture".into())
    }
}

fn folder_rel(folder: &str) -> String {
    format!("{META}/{DIR}/{folder}")
}

fn file_rel(id: &str, person: &str) -> Result<String, String> {
    let (folder, pic) = split(id)?;
    Ok(format!("{}/{pic}.{person}", folder_rel(folder)))
}

/// Keep only known emojis, each once, in palette order.
fn clean<S: AsRef<str>>(emojis: &[S]) -> Vec<&'static str> {
    REACTIONS.iter().copied().filter(|r| emojis.iter().any(|e| e.as_ref().trim() == *r)).collect()
}

/// One reaction file → (name, emojis).
fn parse(content: &str) -> Option<(String, Vec<&'static str>)> {
    let line = content.lines().next()?;
    let (name, emojis) = line.split_once('\t')?;
    let emojis = clean(&emojis.split(' ').collect::<Vec<_>>());
    (!name.trim().is_empty() && !emojis.is_empty()).then(|| (name.trim().to_string(), emojis))
}

/// All reactions in the gallery folder (the target, or the rclone mirror):
/// "<folder>/<picture>" → (person, name, emojis), sorted by person.
pub fn read_all(dir: &Path) -> HashMap<String, Vec<Person>> {
    let mut out: HashMap<String, Vec<Person>> = HashMap::new();
    let base = dir.join(META).join(DIR);
    for folder in fs::read_dir(&base).into_iter().flatten().flatten() {
        let fname = folder.file_name().to_string_lossy().to_string();
        for f in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            // a Drive conflict copy ("<picture>.<person> (1)") counts as the same person
            let name = name.split(" (").next().unwrap_or(&name);
            let Some((pic, person)) = name.split_once('.') else { continue };
            let Some((who, emojis)) = fs::read_to_string(f.path()).ok().as_deref().and_then(parse) else { continue };
            let list = out.entry(format!("{fname}/{pic}")).or_default();
            match list.iter_mut().find(|(p, _, _)| p == person) {
                Some(e) => e.2 = clean(&[e.2.clone(), emojis].concat()),
                None => list.push((person.to_string(), who, emojis)),
            }
        }
    }
    for list in out.values_mut() {
        list.sort();
    }
    out
}

/// Per emoji, who reacted.
pub fn summarize(people: &[Person], me: &str) -> Vec<Reaction> {
    REACTIONS
        .iter()
        .filter_map(|r| {
            let who: Vec<_> = people.iter().filter(|(_, _, e)| e.contains(r)).collect();
            (!who.is_empty()).then(|| Reaction {
                emoji: r.to_string(),
                names: who.iter().map(|(_, n, _)| n.clone()).collect(),
                mine: who.iter().any(|(p, _, _)| p == me),
            })
        })
        .collect()
}

/// Set my reactions on a team picture (empty: none). Returns all reactions on it.
pub fn set(id: &str, emojis: &[String]) -> Result<Vec<Reaction>, String> {
    let t = share::target()?;
    let (name, me) = share::me()?;
    let rel = file_rel(id, &me)?;
    let dir = share::team_dir()?;
    let mirror = dir.join(&rel);
    let emojis = clean(emojis);
    if emojis.is_empty() {
        share::rm(&t, &rel)?;
        if matches!(t, Target::Rclone(_)) {
            let _ = fs::remove_file(&mirror);
        }
    } else {
        let content = format!("{}\t{}\n", name.replace(['\t', '\n'], " "), emojis.join(" "));
        let tmp = share::tmp_file(&format!("reaction-{me}"));
        fs::write(&tmp, &content).map_err(|e| e.to_string())?;
        let res = share::put(&t, &tmp, &rel);
        let _ = fs::remove_file(&tmp);
        res?;
        if matches!(t, Target::Rclone(_)) {
            let _ = fs::create_dir_all(mirror.parent().unwrap());
            let _ = fs::write(&mirror, content);
        }
    }
    Ok(summarize(read_all(&dir).get(id).map(Vec::as_slice).unwrap_or_default(), &me))
}

/// Everyone's reactions on a picture, when it leaves the gallery. Best effort.
pub fn rm_picture(t: &Target, stem: &str) {
    let Ok((folder, pic)) = split(stem) else { return };
    rm_matching(t, &folder_rel(folder), &format!("/{pic}.*"), |n| n.starts_with(&format!("{pic}.")));
}

/// My reactions on all pictures ("Unshare all"). Best effort.
pub fn rm_mine(t: &Target, me: &str) {
    let suffix = format!(".{me}");
    rm_matching(t, &format!("{META}/{DIR}"), &format!("**{suffix}"), |n| n.split(" (").next().unwrap_or(n).ends_with(&suffix));
}

/// Delete the files below `rel` whose name `matches`: in a folder directly,
/// on rclone with one filtered call (`include`), then in the mirror too.
fn rm_matching(t: &Target, rel: &str, include: &str, matches: impl Fn(&str) -> bool) {
    let local = |base: &Path| {
        let mut dirs = vec![base.join(rel)];
        while let Some(d) = dirs.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if matches(&e.file_name().to_string_lossy()) {
                    let _ = fs::remove_file(&p);
                }
            }
            let _ = fs::remove_dir(&d); // only if now empty
        }
    };
    match t {
        Target::Folder(base) => local(base),
        Target::Rclone(base) => {
            let dir = format!("{base}/{rel}");
            match share::rclone(&["delete", &dir, "--include", include]) {
                Err(e) if !e.contains("not found") => {
                    let _ = share::rclone(&["delete", "--drive-use-trash=true", &dir, "--include", include]);
                }
                _ => {}
            }
            if let Ok(mirror) = share::team_dir() {
                local(&mirror);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_stay_inside_the_gallery() {
        assert!(split("repo/20261124-kim-0000abcd").is_ok());
        assert!(split("other-repos/20261124-juergen-gross-0000abcd").is_ok());
        for bad in ["../x/20261124-kim-0000abcd", ".meta/20261124-kim-0000abcd", "repo/../20261124-kim-0000abcd", "repo", "repo/x", "repo/20261124-kim-0000abcd.jpg", "a/b/20261124-kim-0000abcd"] {
            assert!(split(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_known_emojis_once() {
        assert_eq!(clean(&["🔥", "👍", "💩", "🔥", "<b>"]), vec!["👍", "🔥"]);
        assert_eq!(parse("Kim\t🎉 nope 👍\n"), Some(("Kim".into(), vec!["👍", "🎉"])));
        assert_eq!(parse("Kim\tnope"), None);
        assert_eq!(parse("no tab"), None);
    }
}
