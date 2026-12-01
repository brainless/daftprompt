//! Whether a project's setup commands have already been run in a folder.
//!
//! A setup command leaves something behind: `npm install` a `node_modules`
//! directory, `python3 -m venv .venv` a `.venv/pyvenv.cfg`, `pip install` a
//! package's `.dist-info` in the environment's `site-packages`, and
//! `cp .env.example .env` the copy. [`setup_checks`] recognizes those commands
//! from their text and looks for that trace under the requested folder.
//!
//! These checks run when a result is delivered, not when the Operator runs:
//! the folder changes whenever the user runs a command, and a stored result
//! may be reused for another checkout of the project. They only test whether
//! fixed paths exist (and list one `site-packages` directory); no file is read
//! and nothing is run. The paths are usually ignored or hidden (`node_modules`,
//! `.venv`), so the checks use the filesystem directly rather than the
//! protected [`ProjectFiles`](crate::project_tools::ProjectFiles) backend, and
//! never look outside the root, including through symbolic links.
//!
//! A command that is not recognized, or whose trace may live outside the
//! project (Poetry's default environments), gets no check rather than a guess.

use std::path::{Component, Path, PathBuf};

use daftprompt_types::{CommandKind, ProjectCommand, SetupCheck, SetupState};

/// The most `site-packages` entries examined for one environment.
const MAX_SITE_PACKAGES_ENTRIES: usize = 5_000;

/// Distributions a fresh virtual environment may already contain.
const BOOTSTRAP_DISTRIBUTIONS: [&str; 4] = ["pip", "setuptools", "wheel", "distribute"];

/// A check for every `setup` command of `commands` that can be checked, in
/// command order. `root` is the requested path's folder; each command's
/// `working_dir` is relative to it.
pub fn setup_checks(root: &Path, commands: &[ProjectCommand]) -> Vec<SetupCheck> {
    let Ok(root) = root.canonicalize() else {
        return Vec::new();
    };
    commands
        .iter()
        .filter(|command| command.kind == CommandKind::Setup)
        .filter_map(|command| {
            let (state, checked_path) = check(&root, &command.working_dir, &command.command)?;
            Some(SetupCheck {
                command_id: command.id.clone(),
                state,
                checked_path,
            })
        })
        .collect()
}

/// What a recognized setup command leaves behind, relative to its directory.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Probe {
    /// The path exists. With `absent_unknown`, a missing path proves nothing
    /// (the trace may live outside the project), so there is no check.
    Exists { path: String, absent_unknown: bool },
    /// The virtual environment at `venv` has a package other than its
    /// bootstrap tools installed.
    VenvPackages { venv: String },
}

/// The probe for `command`, or `None` when it is not a recognized setup step.
fn probe(command: &str) -> Option<Probe> {
    // One plain command only: no chaining, redirection, substitution or quoting.
    if command.chars().any(|c| {
        matches!(
            c,
            '&' | ';' | '|' | '<' | '>' | '$' | '`' | '"' | '\'' | '\\'
        )
    }) {
        return None;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let (&program, args) = words.split_first()?;
    let positional: Vec<&str> = args
        .iter()
        .copied()
        .filter(|a| !a.starts_with('-'))
        .collect();
    let exists = |path: &str| Probe::Exists {
        path: path.to_owned(),
        absent_unknown: false,
    };

    // pip from a virtual environment: `.venv/bin/pip install ...` or
    // `.venv/bin/python -m pip install ...`.
    if let Some((venv, tool)) = program.rsplit_once("/bin/") {
        let pip_install = (tool.starts_with("pip") && positional.first() == Some(&"install"))
            || (tool.starts_with("python")
                && args.first() == Some(&"-m")
                && args.get(1) == Some(&"pip")
                && args.get(2) == Some(&"install"));
        return pip_install.then(|| Probe::VenvPackages {
            venv: venv.to_owned(),
        });
    }

    match program {
        // Installing the project's dependencies, not adding a package.
        "npm" | "pnpm" | "yarn" | "bun" => {
            let install = match positional.as_slice() {
                [] => program == "yarn" && args.is_empty(),
                [verb] => matches!(*verb, "install" | "i" | "ci"),
                _ => false,
            };
            install.then(|| exists("node_modules"))
        }
        "uv" => match positional.as_slice() {
            ["sync"] => Some(exists(".venv/pyvenv.cfg")),
            ["venv"] => Some(exists(".venv/pyvenv.cfg")),
            ["venv", dir] => Some(exists(&format!("{dir}/pyvenv.cfg"))),
            _ => None,
        },
        // Poetry keeps environments outside the project unless configured
        // otherwise, so only an in-project one can confirm the install.
        "poetry" => (positional.as_slice() == ["install"]).then(|| Probe::Exists {
            path: ".venv/pyvenv.cfg".to_owned(),
            absent_unknown: true,
        }),
        _ if is_python(program) => match args {
            ["-m", "venv", rest @ ..] => {
                let dirs: Vec<&str> = rest
                    .iter()
                    .copied()
                    .filter(|a| !a.starts_with('-'))
                    .collect();
                match dirs.as_slice() {
                    [dir] => Some(exists(&format!("{dir}/pyvenv.cfg"))),
                    _ => None,
                }
            }
            _ => None,
        },
        // Creating a local file from a template, such as `.env`.
        "cp" if args.len() == 2 && positional.len() == 2 && !positional[1].ends_with('/') => {
            Some(exists(positional[1]))
        }
        _ => None,
    }
}

/// `python`, `python3`, `python3.12`, ...
fn is_python(program: &str) -> bool {
    program
        .strip_prefix("python")
        .is_some_and(|version| version.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Run the probe of `command` in `working_dir` under the canonical `root`.
fn check(root: &Path, working_dir: &str, command: &str) -> Option<(SetupState, String)> {
    match probe(command)? {
        Probe::Exists {
            path,
            absent_unknown,
        } => {
            let relative = join(working_dir, &path)?;
            let full = resolve(root, &relative)?;
            if full.exists() {
                Some((SetupState::Done, relative))
            } else if absent_unknown {
                None
            } else {
                Some((SetupState::Missing, relative))
            }
        }
        Probe::VenvPackages { venv } => {
            let venv_relative = join(working_dir, &venv)?;
            let config = join(&venv_relative, "pyvenv.cfg")?;
            if !resolve(root, &config)?.exists() {
                return Some((SetupState::Missing, config));
            }
            let venv_full = resolve(root, &venv_relative)?;
            let Some(site) = site_packages(&venv_full) else {
                return Some((SetupState::Missing, config));
            };
            let site_relative = site
                .strip_prefix(root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            resolve(root, &site_relative)?;
            let state = if has_installed_package(&site) {
                SetupState::Done
            } else {
                SetupState::Missing
            };
            Some((state, site_relative))
        }
    }
}

/// `dir/path` as a normalized relative path, or `None` when either part is
/// absolute or climbs out with `..`.
fn join(dir: &str, path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in [dir, path] {
        if part.contains('\0') {
            return None;
        }
        for component in Path::new(part).components() {
            match component {
                Component::Normal(name) => parts.push(name.to_str()?.to_owned()),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `root/relative` when its nearest existing ancestor (itself, if it exists)
/// resolves inside `root`, so a symbolic link cannot lead a check elsewhere.
fn resolve(root: &Path, relative: &str) -> Option<PathBuf> {
    let full = root.join(relative);
    let mut existing = full.as_path();
    while !existing.exists() {
        existing = existing.parent()?;
    }
    existing
        .canonicalize()
        .ok()?
        .starts_with(root)
        .then_some(full)
}

/// The environment's `site-packages`: `lib/python*/site-packages` on Unix,
/// `Lib/site-packages` on Windows.
fn site_packages(venv: &Path) -> Option<PathBuf> {
    let windows = venv.join("Lib").join("site-packages");
    if windows.is_dir() {
        return Some(windows);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(venv.join("lib"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("python"))
        .map(|entry| entry.path().join("site-packages"))
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Whether `site` holds the metadata of a distribution other than the tools
/// a new environment starts with.
fn has_installed_package(site: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(site) else {
        return false;
    };
    entries
        .filter_map(Result::ok)
        .take(MAX_SITE_PACKAGES_ENTRIES)
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Some(stem) = name
                .strip_suffix(".dist-info")
                .or_else(|| name.strip_suffix(".egg-info"))
                .or_else(|| name.strip_suffix(".egg-link"))
            else {
                return false;
            };
            let distribution = stem.split('-').next().unwrap_or(stem);
            !BOOTSTRAP_DISTRIBUTIONS.contains(&distribution)
        })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use daftprompt_types::CommandOrigin;

    use super::*;

    fn exists(path: &str) -> Option<Probe> {
        Some(Probe::Exists {
            path: path.to_owned(),
            absent_unknown: false,
        })
    }

    #[test]
    fn recognizes_install_commands_and_ignores_others() {
        assert_eq!(probe("npm install"), exists("node_modules"));
        assert_eq!(probe("npm ci"), exists("node_modules"));
        assert_eq!(probe("pnpm i --frozen-lockfile"), exists("node_modules"));
        assert_eq!(probe("yarn"), exists("node_modules"));
        assert_eq!(probe("bun install"), exists("node_modules"));
        assert_eq!(probe("npm install left-pad"), None);
        assert_eq!(probe("npm run dev"), None);
        assert_eq!(probe("npm install && npm run build"), None);

        assert_eq!(probe("python3 -m venv .venv"), exists(".venv/pyvenv.cfg"));
        assert_eq!(probe("python3.12 -m venv env"), exists("env/pyvenv.cfg"));
        assert_eq!(probe("uv sync"), exists(".venv/pyvenv.cfg"));
        assert_eq!(probe("uv venv"), exists(".venv/pyvenv.cfg"));
        assert_eq!(
            probe("poetry install"),
            Some(Probe::Exists {
                path: ".venv/pyvenv.cfg".to_owned(),
                absent_unknown: true,
            })
        );
        let venv = Some(Probe::VenvPackages {
            venv: ".venv".to_owned(),
        });
        assert_eq!(probe(".venv/bin/pip install -r requirements.txt"), venv);
        assert_eq!(probe(".venv/bin/pip install -e ."), venv);
        assert_eq!(probe(".venv/bin/python -m pip install -e ."), venv);
        assert_eq!(probe(".venv/bin/pytest"), None);

        assert_eq!(probe("cp .env.example .env"), exists(".env"));
        assert_eq!(probe("cp -r a b"), None);
        assert_eq!(probe("cargo build"), None);
        assert_eq!(probe("pythonista -m venv x"), None);
    }

    #[test]
    fn joined_paths_stay_relative() {
        assert_eq!(
            join("web", "node_modules").as_deref(),
            Some("web/node_modules")
        );
        assert_eq!(
            join("", "./.venv/pyvenv.cfg").as_deref(),
            Some(".venv/pyvenv.cfg")
        );
        assert_eq!(join("", "../x"), None);
        assert_eq!(join("", "/etc/passwd"), None);
        assert_eq!(join("a/../..", "x"), None);
    }

    fn command(id: &str, text: &str, dir: &str, kind: CommandKind) -> ProjectCommand {
        ProjectCommand {
            id: id.to_owned(),
            label: id.to_owned(),
            command: text.to_owned(),
            working_dir: dir.to_owned(),
            kind,
            language: None,
            origin: CommandOrigin::Detected,
            citation_indexes: vec![1],
        }
    }

    #[test]
    fn checks_setup_commands_against_the_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("web/node_modules")).unwrap();
        fs::create_dir_all(root.join("api/.venv/lib/python3.12/site-packages/pip-24.0.dist-info"))
            .unwrap();
        fs::write(root.join("api/.venv/pyvenv.cfg"), "home = /usr/bin\n").unwrap();

        let commands = vec![
            command("c1", "npm install", "web", CommandKind::Setup),
            command("c2", "npm install", "", CommandKind::Setup),
            command("c3", "npm run dev", "web", CommandKind::Dev),
            command("c4", "python3 -m venv .venv", "api", CommandKind::Setup),
            command(
                "c5",
                ".venv/bin/pip install -r requirements.txt",
                "api",
                CommandKind::Setup,
            ),
            command("c6", "poetry install", "", CommandKind::Setup),
            command("c7", "make bootstrap", "", CommandKind::Setup),
        ];
        let checks = setup_checks(root, &commands);
        let summary: Vec<(&str, SetupState, &str)> = checks
            .iter()
            .map(|c| (c.command_id.as_str(), c.state, c.checked_path.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("c1", SetupState::Done, "web/node_modules"),
                ("c2", SetupState::Missing, "node_modules"),
                ("c4", SetupState::Done, "api/.venv/pyvenv.cfg"),
                (
                    "c5",
                    SetupState::Missing,
                    "api/.venv/lib/python3.12/site-packages"
                ),
            ]
        );

        // Installing a real package completes the pip step.
        fs::create_dir_all(
            root.join("api/.venv/lib/python3.12/site-packages/requests-2.32.0.dist-info"),
        )
        .unwrap();
        let checks = setup_checks(root, &commands[4..5]);
        assert_eq!(checks[0].state, SetupState::Done);
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_out_of_the_root_are_not_followed() {
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir_all(outside.path().join("node_modules")).unwrap();
        let temp = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), temp.path().join("linked")).unwrap();
        let commands = vec![command("c1", "npm install", "linked", CommandKind::Setup)];
        assert!(setup_checks(temp.path(), &commands).is_empty());
    }
}
