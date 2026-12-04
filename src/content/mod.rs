//! Data-driven content: species, plants and decorations.
//!
//! The [`ContentRegistry`] starts from built-in definitions embedded in the
//! binary, then layers custom definitions from the user's content directory
//! on top:
//!
//! ```text
//! ~/.local/share/termquarium/content/   ($XDG_DATA_HOME/termquarium/content/)
//!   species/*.toml   [[species]] tables  (FishSpeciesDef)
//!   plants/*.toml    [[plant]] tables    (PlantSpeciesDef)
//!   decor/*.toml     [[decor]] tables    (DecorationDef)
//! ```
//!
//! Files are read in name order. A custom definition whose `id` matches an
//! existing one replaces it, so built-ins can be re-tuned without forking.
//!
//! Loading never fails: an unreadable or malformed file is skipped, an invalid
//! definition is dropped, and each problem is recorded as a [`ContentIssue`]
//! for the UI to show. Everything that did load is still usable.

mod schema;
mod validate;

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;

pub use schema::*;
pub use validate::Validate;

const BUILTIN_SPECIES: &str = include_str!("defaults/species.toml");
const BUILTIN_PLANTS: &str = include_str!("defaults/plants.toml");
const BUILTIN_DECOR: &str = include_str!("defaults/decor.toml");

/// Where a definition, or a problem with one, came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Embedded in the binary; the name is the embedded file's.
    Builtin(&'static str),
    File(PathBuf),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Builtin(name) => write!(f, "built-in {name}"),
            Source::File(path) => write!(f, "{}", path.display()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    /// A directory couldn't be created or a file couldn't be read.
    Io,
    /// The file isn't valid TOML or doesn't match the schema.
    Parse,
    /// A definition parsed but failed validation and was skipped.
    Invalid,
    /// Two custom definitions share an id; the later one was kept.
    Duplicate,
    /// Entries of the wrong kind for the directory were ignored.
    Misplaced,
}

/// A non-fatal problem found while loading content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentIssue {
    pub kind: IssueKind,
    pub source: Source,
    /// The definition's id, when the problem is with a single definition.
    pub entry: Option<String>,
    pub message: String,
}

impl fmt::Display for ContentIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.source)?;
        if let Some(entry) = &self.entry {
            write!(f, " [{entry}]")?;
        }
        write!(f, ": {}", self.message)
    }
}

/// Shape of every content file. Each key is optional so a file only needs
/// the one its directory expects; unknown top-level keys are an error.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContentFile {
    #[serde(default)]
    species: Vec<FishSpeciesDef>,
    #[serde(default)]
    plant: Vec<PlantSpeciesDef>,
    #[serde(default)]
    decor: Vec<DecorationDef>,
}

/// One kind of content: where it lives on disk and how it's keyed.
trait Content: DeserializeOwned + Validate {
    /// Subdirectory of the content directory.
    const DIR: &'static str;
    /// Top-level array-of-tables key in a content file.
    const KEY: &'static str;
    fn id(&self) -> &str;
    fn take(file: &mut ContentFile) -> Vec<Self>;
    fn catalog(reg: &mut ContentRegistry) -> &mut Catalog<Self>;
}

impl Content for FishSpeciesDef {
    const DIR: &'static str = "species";
    const KEY: &'static str = "species";
    fn id(&self) -> &str {
        &self.id
    }
    fn take(file: &mut ContentFile) -> Vec<Self> {
        std::mem::take(&mut file.species)
    }
    fn catalog(reg: &mut ContentRegistry) -> &mut Catalog<Self> {
        &mut reg.species
    }
}

impl Content for PlantSpeciesDef {
    const DIR: &'static str = "plants";
    const KEY: &'static str = "plant";
    fn id(&self) -> &str {
        &self.id
    }
    fn take(file: &mut ContentFile) -> Vec<Self> {
        std::mem::take(&mut file.plant)
    }
    fn catalog(reg: &mut ContentRegistry) -> &mut Catalog<Self> {
        &mut reg.plants
    }
}

impl Content for DecorationDef {
    const DIR: &'static str = "decor";
    const KEY: &'static str = "decor";
    fn id(&self) -> &str {
        &self.id
    }
    fn take(file: &mut ContentFile) -> Vec<Self> {
        std::mem::take(&mut file.decor)
    }
    fn catalog(reg: &mut ContentRegistry) -> &mut Catalog<Self> {
        &mut reg.decor
    }
}

/// Definitions of one kind, in load order, looked up by id.
#[derive(Debug, Clone)]
pub struct Catalog<T> {
    items: Vec<(T, Source)>,
    index: HashMap<String, usize>,
}

impl<T> Default for Catalog<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            index: HashMap::new(),
        }
    }
}

#[cfg(test)]
impl Catalog<FishSpeciesDef> {
    /// Add or replace a species, as a custom content file would.
    pub fn insert_for_test(&mut self, def: FishSpeciesDef) {
        let id = def.id.clone();
        self.insert(&id, def, Source::Builtin("test"));
    }
}

impl<T> Catalog<T> {
    /// Add or replace by id, returning where the replaced definition came from.
    fn insert(&mut self, id: &str, def: T, source: Source) -> Option<Source> {
        match self.index.get(id) {
            Some(&i) => Some(std::mem::replace(&mut self.items[i], (def, source)).1),
            None => {
                self.index.insert(id.to_owned(), self.items.len());
                self.items.push((def, source));
                None
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&T> {
        self.index.get(id).map(|&i| &self.items[i].0)
    }

    /// Where the definition with this id was loaded from.
    pub fn source(&self, id: &str) -> Option<&Source> {
        self.index.get(id).map(|&i| &self.items[i].1)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter().map(|(def, _)| def)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Every species, plant and decoration available to the simulation.
#[derive(Debug, Clone, Default)]
pub struct ContentRegistry {
    pub species: Catalog<FishSpeciesDef>,
    pub plants: Catalog<PlantSpeciesDef>,
    pub decor: Catalog<DecorationDef>,
    issues: Vec<ContentIssue>,
}

impl ContentRegistry {
    /// Built-in content only.
    pub fn builtin() -> Self {
        let mut reg = Self::default();
        reg.load_str::<FishSpeciesDef>(BUILTIN_SPECIES, Source::Builtin("species.toml"));
        reg.load_str::<PlantSpeciesDef>(BUILTIN_PLANTS, Source::Builtin("plants.toml"));
        reg.load_str::<DecorationDef>(BUILTIN_DECOR, Source::Builtin("decor.toml"));
        reg
    }

    /// Built-in content plus anything in the user's content directory
    /// (see [`content_dir`]), creating its subdirectories if missing.
    pub fn load() -> Self {
        match content_dir() {
            Some(dir) => Self::load_from(&dir),
            None => {
                let mut reg = Self::builtin();
                reg.issues.push(ContentIssue {
                    kind: IssueKind::Io,
                    source: Source::File(PathBuf::from("~/.local/share/termquarium/content")),
                    entry: None,
                    message:
                        "neither $XDG_DATA_HOME nor $HOME is set; only built-in content was loaded"
                            .into(),
                });
                reg
            }
        }
    }

    /// Built-in content plus custom content from `dir`, creating its
    /// `species/`, `plants/` and `decor/` subdirectories if missing.
    pub fn load_from(dir: &Path) -> Self {
        let mut reg = Self::builtin();
        reg.load_dir::<FishSpeciesDef>(dir);
        reg.load_dir::<PlantSpeciesDef>(dir);
        reg.load_dir::<DecorationDef>(dir);
        reg
    }

    /// Problems found while loading, in the order they were found.
    pub fn issues(&self) -> &[ContentIssue] {
        &self.issues
    }

    fn issue(
        &mut self,
        kind: IssueKind,
        source: &Source,
        entry: Option<&str>,
        message: impl Into<String>,
    ) {
        self.issues.push(ContentIssue {
            kind,
            source: source.clone(),
            entry: entry.map(str::to_owned),
            message: message.into(),
        });
    }

    fn load_dir<T: Content>(&mut self, root: &Path) {
        let dir = root.join(T::DIR);
        if let Err(err) = fs::create_dir_all(&dir) {
            self.issue(
                IssueKind::Io,
                &Source::File(dir),
                None,
                format!("could not create directory: {err}"),
            );
            return;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                self.issue(
                    IssueKind::Io,
                    &Source::File(dir),
                    None,
                    format!("could not read directory: {err}"),
                );
                return;
            }
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
                    && p.is_file()
            })
            .collect();
        files.sort();

        for path in files {
            let source = Source::File(path.clone());
            match fs::read_to_string(&path) {
                Ok(text) => self.load_str::<T>(&text, source),
                Err(err) => self.issue(
                    IssueKind::Io,
                    &source,
                    None,
                    format!("could not read file: {err}"),
                ),
            }
        }
    }

    /// Parse one file's worth of `T` definitions and add the valid ones.
    fn load_str<T: Content>(&mut self, text: &str, source: Source) {
        let mut file: ContentFile = match toml::from_str(text) {
            Ok(file) => file,
            Err(err) => {
                let msg = format!(
                    "skipped, not valid {} content:\n{}",
                    T::KEY,
                    err.to_string().trim_end()
                );
                self.issue(IssueKind::Parse, &source, None, msg);
                return;
            }
        };

        let defs = T::take(&mut file);
        for (key, dir, count) in [
            ("species", "species", file.species.len()),
            ("plant", "plants", file.plant.len()),
            ("decor", "decor", file.decor.len()),
        ] {
            if count > 0 {
                let msg = format!(
                    "ignored {count} [[{key}]] entr{}: put them in content/{dir}/",
                    plural(count)
                );
                self.issue(IssueKind::Misplaced, &source, None, msg);
            }
        }

        let mut seen_here: Vec<String> = Vec::new();
        for def in defs {
            let problems = def.problems();
            let id = def.id().to_owned();
            if !problems.is_empty() {
                let label = if id.is_empty() {
                    None
                } else {
                    Some(id.as_str())
                };
                let msg = format!(
                    "skipped invalid {}:\n  - {}",
                    T::KEY,
                    problems.join("\n  - ")
                );
                self.issue(IssueKind::Invalid, &source, label, msg);
                continue;
            }
            let dup_here = seen_here.contains(&id);
            seen_here.push(id.clone());
            let replaced = T::catalog(self).insert(&id, def, source.clone());
            if dup_here {
                let msg = "defined more than once in this file; the last definition was kept";
                self.issue(IssueKind::Duplicate, &source, Some(&id), msg);
            } else if let Some(prev @ Source::File(_)) = replaced {
                // Overriding a built-in is the point; overriding another
                // custom file is probably an accident, so say which one won.
                self.issue(
                    IssueKind::Duplicate,
                    &source,
                    Some(&id),
                    format!("replaces the definition from {prev}"),
                );
            }
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "y" } else { "ies" }
}

/// termquarium's data directory: `$XDG_DATA_HOME/termquarium`, falling back
/// to `~/.local/share/termquarium`. Holds custom content and the save file.
pub fn data_dir() -> Option<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })?;
    Some(data_home.join("termquarium"))
}

/// The user's custom content directory: `$XDG_DATA_HOME/termquarium/content`,
/// falling back to `~/.local/share/termquarium/content`.
pub fn content_dir() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("content"))
}

#[cfg(test)]
mod tests;
