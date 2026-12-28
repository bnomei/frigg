//! Where Composer looks for classes, to choose between files that declare the same one.

use std::sync::Arc;

use frigg_scip::{Budget, stored};
use serde_json::Value;

stored! {
    /// One `composer.json` of the repository.
    #[derive(Debug, Default)]
    pub struct Manifest {
        /// Prefixes of names in lower case, with the directories that their files are in.
        prefixes: Vec<(Box<str>, Box<str>)>,
        /// The same for the older rule, where `_` in the name of a class separates directories too.
        old_prefixes: Vec<(Box<str>, Box<str>)>,
        /// Files that are always loaded.
        files: Vec<Box<str>>,
        /// Whether it asks for Laravel, or for a part of it.
        pub has_laravel: bool,
    }
}

/// The rules of all manifests with their directories, those in deeper ones first. A directory has a
/// `/` behind it, and the root is nothing. A manifest is `None` if nobody knows what it says.
#[derive(Debug, Default)]
pub(crate) struct Autoload(Vec<(Arc<str>, Option<Manifest>)>);

/// Follows a path from a directory, given by the names that lead to it. Returns `None` if it leads
/// out of the repository.
pub(crate) fn follow<'p>(directory: &mut Vec<&'p str>, path: &'p str) -> Option<()> {
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                directory.pop()?;
            }
            name => directory.push(name),
        }
    }
    Some(())
}

/// Puts a relative path behind a directory. Returns `None` if it leads out of the repository.
pub(crate) fn join(directory: &str, path: &str) -> Option<Box<str>> {
    let mut names = Vec::new();
    follow(&mut names, directory)?;
    follow(&mut names, path)?;
    Some(names.join("/").into())
}

fn texts(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text],
        Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

impl Manifest {
    /// Reads a `composer.json`. One that is no JSON says nothing, also to Composer.
    pub(crate) fn read(path: &str, text: &str, budget: &Budget) -> Self {
        let mut manifest = Self::default();
        let directory = path.strip_suffix("composer.json").unwrap_or_default();
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return manifest;
        };
        let sections = ["autoload", "autoload-dev"]
            .iter()
            .filter_map(|name| value.get(name));
        for section in sections {
            let rules = |rule: &str| {
                let prefixes = section.get(rule).and_then(Value::as_object);
                let paths = prefixes.into_iter().flatten().flat_map(|(prefix, paths)| {
                    texts(paths).into_iter().map(move |path| (&**prefix, path))
                });
                let paths = paths.take_while(|(prefix, _)| {
                    budget.spend(1 + (prefix.len() + directory.len()) / 16)
                });
                let paths = paths.filter_map(|(prefix, path)| {
                    Some((prefix.to_ascii_lowercase().into(), join(directory, path)?))
                });
                paths.collect::<Vec<_>>()
            };
            manifest.prefixes.extend(rules("psr-4"));
            manifest.old_prefixes.extend(rules("psr-0"));
            let files = section
                .get("files")
                .map(texts)
                .unwrap_or_default()
                .into_iter();
            let files = files.take_while(|_| budget.spend(1 + directory.len() / 16));
            manifest
                .files
                .extend(files.filter_map(|path| join(directory, path)));
        }
        let packages = ["require", "require-dev"]
            .iter()
            .filter_map(|name| value.get(name)?.as_object())
            .flat_map(|packages| packages.keys());
        manifest.has_laravel = packages
            .take_while(|_| budget.spend(1))
            .any(|name| name == "laravel/framework" || name.starts_with("illuminate/"));
        manifest
    }

    /// What it takes to compare a path with all rules.
    fn work(&self) -> usize {
        let rules = self.prefixes.iter().chain(&self.old_prefixes);
        let rules = rules.map(|(prefix, directory)| 4 + (prefix.len() + directory.len()) / 16);
        let files = self.files.iter().map(|file| 4 + file.len() / 16);
        4 + rules.chain(files).sum::<usize>()
    }

    /// Whether Composer finds a class in a file.
    fn loads_class(&self, name: &str, path: &str) -> bool {
        let Some(path) = path.strip_suffix(".php") else {
            return false;
        };
        let matches = |(prefix, directory): &(Box<str>, Box<str>), is_old: bool| {
            let has_prefix = name.len() > prefix.len()
                && name.is_char_boundary(prefix.len())
                && name[..prefix.len()].eq_ignore_ascii_case(prefix);
            let Some(rest) = path.strip_prefix(&**directory) else {
                return false;
            };
            let rest = match directory.is_empty() {
                true => rest,
                false => match rest.strip_prefix('/') {
                    Some(rest) => rest,
                    None => return false,
                },
            };
            let own = if is_old {
                name
            } else {
                name.get(prefix.len()..).unwrap_or("")
            };
            // `_` separates directories only in the class itself.
            let class_at = own.rfind('\\').map_or(0, |at| at + 1);
            let same = |(at, (one, other)): (usize, (u8, u8))| match one {
                b'\\' => other == b'/',
                b'_' if is_old && at >= class_at => other == b'/',
                _ => one == other,
            };
            has_prefix
                && own.len() == rest.len()
                && own.bytes().zip(rest.bytes()).enumerate().all(same)
        };
        self.prefixes.iter().any(|rule| matches(rule, false))
            || self.old_prefixes.iter().any(|rule| matches(rule, true))
    }
}

impl Autoload {
    /// Puts manifests together, given with their paths.
    pub(crate) fn new(manifests: impl Iterator<Item = (String, Option<Manifest>)>) -> Self {
        let manifests = manifests.map(|(path, manifest)| {
            let directory = path.strip_suffix("composer.json").unwrap_or_default();
            (directory.into(), manifest)
        });
        let mut manifests = manifests.collect::<Vec<(Arc<str>, _)>>();
        // The nearest one around a file comes first.
        manifests.sort_by(|(one, _), (other, _)| {
            other.len().cmp(&one.len()).then_with(|| one.cmp(other))
        });
        Self(manifests)
    }

    /// The directory of the application or package that a file belongs to, with a `/` at the end.
    pub(crate) fn directory(&self, path: &str, budget: &Budget) -> Arc<str> {
        if !budget.spend(self.0.len()) {
            return Arc::default();
        }
        let mut around = self.0.iter();
        let around = around.find(|(directory, _)| path.starts_with(&**directory));
        around
            .map(|(directory, _)| directory.clone())
            .unwrap_or_default()
    }

    /// The namespace of the classes in `app/`, for the application that a file belongs to. It ends
    /// with `\\` and is in lower case. `Err` if a manifest could say it that nobody can read.
    pub(crate) fn own_namespace(&self, path: &str, budget: &Budget) -> Result<Option<&str>, ()> {
        let around = self.0.iter();
        for (directory, manifest) in around.filter(|(around, _)| path.starts_with(&**around)) {
            let manifest = manifest.as_ref().ok_or(())?;
            if !budget.spend(manifest.work()) {
                return Err(());
            }
            let mut prefixes = manifest.prefixes.iter();
            let own = prefixes.find(|(_, path)| {
                let path = path.strip_prefix(&**directory);
                path == Some("app")
            });
            if let Some((prefix, _)) = own {
                return Ok(Some(prefix));
            }
        }
        Ok(None)
    }

    /// Chooses the file that the code in `from` gets when it asks for a class, or for a function if
    /// `class` is `None`. Returns its position.
    ///
    /// The manifests around the file decide, the nearest one first. If they load none or several of
    /// the files, all manifests together have to agree on one.
    pub(crate) fn choose(
        &self,
        class: Option<&str>,
        from: &str,
        paths: &[&str],
        spend: &dyn Fn(usize) -> bool,
    ) -> Option<usize> {
        let loads = |manifest: &Manifest, path: &str| match class {
            Some(name) => manifest.loads_class(name, path),
            None => manifest.files.iter().any(|file| **file == *path),
        };
        // `Err` if several files are loaded, or if that is not known.
        let only = |found: Option<usize>, manifest: &Option<Manifest>| {
            let manifest = manifest.as_ref().ok_or(())?;
            if !spend(manifest.work().saturating_mul(paths.len())) {
                return Err(());
            }
            let mut loaded = (0..paths.len()).filter(|at| loads(manifest, paths[*at]));
            loaded.try_fold(found, |found, at| match found {
                Some(found) if found != at => Err(()),
                _ => Ok(Some(at)),
            })
        };
        if !spend(self.0.len()) {
            return None;
        }
        let around = self
            .0
            .iter()
            .filter(|(directory, _)| from.starts_with(&**directory));
        for (_, manifest) in around {
            match (manifest, only(None, manifest)) {
                (_, Ok(Some(found))) => return Some(found),
                // This one could have settled it.
                (None, _) => return None,
                _ => {}
            }
        }
        let mut all = self.0.iter();
        all.try_fold(None, |found, (_, manifest)| only(found, manifest))
            .ok()?
    }
}

#[cfg(test)]
mod tests {
    use frigg_scip::check::{self, Texts};

    use crate::Php;

    #[test]
    fn the_nearest_manifest_decides_between_files_with_the_same_class() {
        let class = "<?php namespace App\\Http; class Kernel {}";
        let user = "<?php new \\App\\Http\\Kernel;";
        let files = [
            (
                "composer.json",
                r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#,
            ),
            ("app/Http/Kernel.php", class),
            ("app/a.php", user),
            (
                "old/composer.json",
                r#"{"autoload-dev": {"psr-0": {"Old_": "lib/"}}}"#,
            ),
            ("old/lib/Old/One.php", "<?php class Old_One {}"),
            ("old/lib/Old_One.php", "<?php class Old_One {}"),
            ("old/a.php", "<?php new Old_One;"),
            (
                "other/composer.json",
                r#"{"autoload": {"psr-4": {"App\\": ["src"]}}}"#,
            ),
            ("other/src/Http/Kernel.php", class),
            ("other/a.php", user),
            ("tests/Kernel.php", class),
        ];
        let texts = files
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()));
        let mut texts = texts.collect::<Texts>();
        let target = |texts: &Texts, path: &str| {
            let run = check::run(&Php, texts, None);
            let text = run.documents[path].to_string();
            let line = text.lines().find(|line| line.contains("->"));
            line.and_then(|line| line.split_once("-> "))
                .map(|(_, symbol)| symbol.to_owned())
        };
        let symbol = |name: &str| Some(format!("frigg php . . {name}"));
        assert_eq!(target(&texts, "app/a.php"), symbol("App/Http/Kernel#"));
        assert_eq!(
            target(&texts, "other/a.php"),
            symbol("App/Http/`Kernel[1]`#")
        );
        assert_eq!(target(&texts, "old/a.php"), symbol("Old_One#"));
        // Another manifest does not load the first file.
        texts.insert("composer.json".to_owned(), "{".to_owned());
        assert_eq!(target(&texts, "app/a.php"), symbol("App/Http/`Kernel[1]`#"));
        texts.remove("other/composer.json");
        assert_eq!(
            target(&texts, "app/a.php").as_deref(),
            Some("frigg open php . kernel.")
        );
    }
}
