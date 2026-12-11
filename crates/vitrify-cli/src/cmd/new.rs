//! `vitrify new <tdd|sdd|unit|contract> <name> [--sdd <slug>]`: writes a
//! template from the binary with its slug, title, id, TDD path and date
//! filled in.
//!
//! - `tdd` writes `<cwd>/<name>.md`.
//! - `sdd` writes the bundle `<cwd>/<name>/` with `sdd.md` and `decisions.md`.
//! - `unit` and `contract` write into the bundle of the SDD `--sdd` names (or
//!   of the repository's only SDD), found in the working tree as it would be
//!   committed, under the next free id: one more than the highest id among the
//!   bundle's files and its `state.json`, so an id is never reused.
//!
//! A file that exists is never overwritten: exit 3. The created paths, relative
//! to the working directory, go to stdout and the next step to stderr.

use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use vitrify_core::content::{self, Template, TemplateVars};
use vitrify_core::spec::{self, Sdd, text};
use vitrify_core::tree::ObjectLoader;

use crate::cli::{NewArgs, NewKind};
use crate::exit;
use crate::git::Repo;
use crate::specs::{self, GitLoader};

pub fn run(args: &NewArgs) -> anyhow::Result<u8> {
    let name = args.name.as_str();
    if !is_slug(name) {
        return Err(exit::refuse(
            format!("`{name}` is not a slug"),
            format!(
                "use lowercase letters, digits and hyphens only, such as `{}`",
                suggest(name)
            ),
        ));
    }
    if args.sdd.is_some() && matches!(args.kind, NewKind::Tdd | NewKind::Sdd) {
        return Err(exit::refuse(
            "--sdd names the SDD a unit or contract belongs to",
            "drop --sdd",
        ));
    }
    let cwd = fs_err::canonicalize(std::env::current_dir()?)?;
    let date = today();
    let vars = TemplateVars {
        slug: name,
        title: &title_of(name),
        date: &date,
        ..TemplateVars::default()
    };
    match args.kind {
        NewKind::Tdd => new_tdd(&cwd, &vars),
        NewKind::Sdd => new_sdd(&cwd, &vars),
        NewKind::Unit => new_part(&cwd, &vars, args.sdd.as_deref(), Part::Unit),
        NewKind::Contract => new_part(&cwd, &vars, args.sdd.as_deref(), Part::Contract),
    }
}

fn new_tdd(cwd: &Path, vars: &TemplateVars<'_>) -> anyhow::Result<u8> {
    let path = cwd.join(format!("{}.md", vars.slug));
    create_file(
        cwd,
        &path,
        &content::fill_template(Template::Tdd.asset().body, vars),
    )?;
    println!("{}", shown(cwd, &path));
    eprintln!(
        "next: fill {} per `vitrify schema tdd`; once it is Approved under `authoring.approval` (\"human\" by default, or \"agent\"), vitrify new sdd {}",
        shown(cwd, &path),
        vars.slug
    );
    Ok(exit::OK)
}

fn new_sdd(cwd: &Path, vars: &TemplateVars<'_>) -> anyhow::Result<u8> {
    let dir = cwd.join(vars.slug);
    // the working tree's specs, when there is a repository whose specs can
    // be read: they say whether the slug is taken and where the TDD is
    let found = Repo::open(cwd)
        .ok()
        .and_then(|repo| specs::working_tree(&repo).ok().map(|m| (repo, m)));
    let mut tdd_path = format!("../{}.md", vars.slug);
    if let Some((repo, (model, mut loader))) = found {
        if let Some(taken) = model.sdd(vars.slug) {
            return Err(exit::refuse(
                format!("an SDD `{}` exists at {}", vars.slug, taken.dir),
                "pick another name, or edit that SDD",
            ));
        }
        if let Some(tdd) = find_tdd(&model, &mut loader, vars.slug) {
            tdd_path = relative(&dir, &repo.toplevel().join(tdd));
        }
    }
    match fs_err::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(exists(cwd, &dir)),
        Err(e) => return Err(e.into()),
    }
    let vars = TemplateVars {
        tdd_path: &tdd_path,
        ..*vars
    };
    let sdd = dir.join("sdd.md");
    create_file(
        cwd,
        &sdd,
        &content::fill_template(Template::Sdd.asset().body, &vars),
    )?;
    let decisions = dir.join("decisions.md");
    create_file(
        cwd,
        &decisions,
        &content::fill_template(Template::Decisions.asset().body, &vars),
    )?;
    println!("{}\n{}", shown(cwd, &sdd), shown(cwd, &decisions));
    eprintln!(
        "next: fill {} per `vitrify schema sdd`, add units with `vitrify new unit <name> --sdd {}`, then vitrify lint",
        shown(cwd, &sdd),
        vars.slug
    );
    Ok(exit::OK)
}

#[derive(Clone, Copy)]
enum Part {
    Unit,
    Contract,
}

impl Part {
    /// `(id prefix, directory in the bundle, template)`.
    fn parts(self) -> (&'static str, &'static str, Template) {
        match self {
            Part::Unit => ("U", "units", Template::Unit),
            Part::Contract => ("C", "contracts", Template::Contract),
        }
    }
}

fn new_part(
    cwd: &Path,
    vars: &TemplateVars<'_>,
    sdd: Option<&str>,
    part: Part,
) -> anyhow::Result<u8> {
    let repo = Repo::open(cwd).map_err(|e| {
        exit::refuse(
            format!("cannot open the repository: {e}"),
            "run vitrify new inside the repository's checkout",
        )
    })?;
    let (model, _loader) = specs::working_tree(&repo)?;
    let bundle = bundle_of(&model, sdd)?;
    let (prefix, folder, template) = part.parts();
    let id = format!("{prefix}-{:03}", next_id(&model, bundle, prefix, folder));
    let path = repo
        .toplevel()
        .join(&bundle.dir)
        .join(folder)
        .join(format!("{id}-{}.md", vars.slug));
    let vars = TemplateVars { id: &id, ..*vars };
    create_file(
        cwd,
        &path,
        &content::fill_template(template.asset().body, &vars),
    )?;
    println!("{}", shown(cwd, &path));
    eprintln!(
        "next: fill {} per `vitrify schema sdd`, then vitrify lint",
        shown(cwd, &path)
    );
    Ok(exit::OK)
}

/// The SDD a unit or contract goes into: the one `--sdd` names, or the
/// repository's only one.
fn bundle_of<'a>(model: &'a spec::Repo, want: Option<&str>) -> anyhow::Result<&'a Sdd> {
    let slugs = model.slugs().join(", ");
    let sdd = match want {
        Some(slug) => model.sdd(slug).ok_or_else(|| {
            if slugs.is_empty() {
                exit::refuse(
                    format!("the working tree has no SDD `{slug}`"),
                    format!("vitrify new sdd {slug}"),
                )
            } else {
                exit::refuse(
                    format!("the working tree has no SDD `{slug}`"),
                    format!("--sdd one of: {slugs}"),
                )
            }
        })?,
        None => match model.sdds.as_slice() {
            [only] => only,
            [] => {
                return Err(exit::refuse(
                    "the working tree has no SDD",
                    "vitrify new sdd <slug>",
                ));
            }
            _ => {
                return Err(exit::refuse(
                    format!("the working tree has several SDDs: {slugs}"),
                    "pass --sdd <slug>",
                ));
            }
        },
    };
    if !sdd.is_supported() {
        return Err(exit::refuse(
            format!(
                "SDD `{}` has schema_version {}, not {}",
                sdd.slug,
                sdd.schema_version,
                spec::SCHEMA_VERSION
            ),
            format!(
                "rewrite {} in schema {} and set `schema_version: {}` (`vitrify schema sdd`)",
                sdd.file.path,
                spec::SCHEMA_VERSION,
                spec::SCHEMA_VERSION
            ),
        ));
    }
    Ok(sdd)
}

/// One more than the highest `<prefix>-###` among the bundle's file names
/// and parsed ids, and, for units, the units of its `state.json`.
fn next_id(model: &spec::Repo, sdd: &Sdd, prefix: &str, folder: &str) -> u32 {
    let dir = if sdd.dir.is_empty() {
        folder.to_string()
    } else {
        format!("{}/{folder}", sdd.dir)
    };
    let from_files = model.tree.under(&dir).iter().filter_map(|e| {
        let name = e.path.strip_prefix(dir.as_str())?.trim_start_matches('/');
        number(
            name.split('-')
                .take(2)
                .collect::<Vec<_>>()
                .join("-")
                .as_str(),
            prefix,
        )
    });
    let ids: Vec<&str> = match prefix {
        "U" => sdd
            .units
            .iter()
            .map(|u| u.id.as_str())
            .chain(
                sdd.state
                    .iter()
                    .flat_map(|s| s.units.keys().map(String::as_str)),
            )
            .collect(),
        _ => sdd.contracts.iter().map(|c| c.id.as_str()).collect(),
    };
    from_files
        .chain(ids.into_iter().filter_map(|id| number(id, prefix)))
        .max()
        .map_or(1, |n| n + 1)
}

/// `n` of `<prefix>-<n>`.
fn number(id: &str, prefix: &str) -> Option<u32> {
    let digits = id.strip_prefix(prefix)?.strip_prefix('-')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The repository path of a TDD whose `tdd:` slug is `slug`: a Markdown file
/// outside every SDD's directory whose front matter says so. The first in
/// path order when several do.
fn find_tdd(model: &spec::Repo, loader: &mut GitLoader, slug: &str) -> Option<String> {
    let outside = |path: &str| {
        !model
            .sdds
            .iter()
            .any(|s| !s.dir.is_empty() && path.starts_with(&format!("{}/", s.dir)))
    };
    let candidates: Vec<(&str, String)> = model
        .tree
        .entries()
        .iter()
        .filter(|e| {
            e.path.ends_with(".md")
                && !e.path.ends_with("sdd.md")
                && matches!(e.kind, vitrify_core::tree::EntryKind::Blob)
                && outside(&e.path)
        })
        .map(|e| (e.path.as_str(), e.oid.clone()))
        .collect();
    let oids: Vec<String> = candidates.iter().map(|(_, o)| o.clone()).collect();
    let blobs = loader.load(&oids).ok()?;
    candidates
        .into_iter()
        .zip(blobs)
        .find_map(|((path, _), bytes)| {
            let doc = String::from_utf8(bytes?).ok()?;
            let split = text::split_front_matter(&doc)?;
            let (fm, _) = text::parse_front_matter(split.block, split.block_line);
            (fm.str("tdd") == Some(slug)).then(|| path.to_string())
        })
}

/// Writes a new file and its directories; never overwrites.
fn create_file(cwd: &Path, path: &Path, body: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs_err::create_dir_all(parent)?;
    }
    match fs_err::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            file.write_all(body.as_bytes())?;
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(exists(cwd, path)),
        Err(e) => Err(e.into()),
    }
}

fn exists(cwd: &Path, path: &Path) -> anyhow::Error {
    exit::refuse(
        format!("{} exists", shown(cwd, path)),
        "pick another name, or edit the file",
    )
}

/// `[a-z0-9-]+`.
fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The slug closest to `name`, for the fix of a refusal.
fn suggest(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "my-spec" } else { out }.to_string()
}

/// `checkout-core` → `Checkout Core`.
fn title_of(name: &str) -> String {
    name.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Today's date in UTC, `YYYY-MM-DD`.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_of_days((secs / 86_400) as i64)
}

/// The civil date of a day count since 1970-01-01.
fn date_of_days(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `to` as a path from the directory `from`, with `..` where it has to
/// climb. Both are absolute.
fn relative(from: &Path, to: &Path) -> String {
    let (a, b): (Vec<Component>, Vec<Component>) =
        (from.components().collect(), to.components().collect());
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..a.len() {
        out.push("..");
    }
    for c in &b[common..] {
        out.push(c);
    }
    out.to_string_lossy().replace('\\', "/")
}

/// A path as the user would type it from `cwd`.
fn shown(cwd: &Path, path: &Path) -> String {
    relative(cwd, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_lowercase_letters_digits_and_hyphens() {
        for ok in ["calc", "checkout-core", "a1", "2-b", "-"] {
            assert!(is_slug(ok), "{ok}");
        }
        for bad in ["", "Calc", "a_b", "a b", "a/b", "a.md", "ä"] {
            assert!(!is_slug(bad), "{bad}");
        }
        assert_eq!(suggest("Checkout Core_2"), "checkout-core-2");
        assert_eq!(suggest("???"), "my-spec");
    }

    #[test]
    fn a_title_capitalizes_each_word_of_the_slug() {
        assert_eq!(
            title_of("streaming-record-parser"),
            "Streaming Record Parser"
        );
        assert_eq!(title_of("u2f-login"), "U2f Login");
    }

    #[test]
    fn dates_are_civil() {
        assert_eq!(date_of_days(0), "1970-01-01");
        assert_eq!(date_of_days(19_782), "2024-02-29");
        assert_eq!(date_of_days(20_693), "2026-08-28");
        assert_eq!(date_of_days(20_784), "2026-11-27");
    }

    #[test]
    fn relative_paths_climb_where_they_must() {
        let p = Path::new;
        assert_eq!(relative(p("/r/a/b"), p("/r/a/b/c.md")), "c.md");
        assert_eq!(relative(p("/r/a/b"), p("/r/docs/t.md")), "../../docs/t.md");
        assert_eq!(relative(p("/r"), p("/r/x/y")), "x/y");
    }

    #[test]
    fn ids_are_read_from_their_text() {
        assert_eq!(number("U-012", "U"), Some(12));
        assert_eq!(number("U-1000", "U"), Some(1000));
        assert_eq!(number("C-012", "U"), None);
        assert_eq!(number("U-", "U"), None);
        assert_eq!(number("U-01a", "U"), None);
    }
}
