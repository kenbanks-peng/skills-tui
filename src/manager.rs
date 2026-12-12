//! Serialized selection, synchronization, and deployment behind one interface.
use crate::{
    config::{Config, Locations, Scope},
    deployment, files,
    repository::{self, Inventory},
    state::{self, Selection, Selections},
};
use anyhow::{Result, ensure};
use fs2::FileExt;
use std::{collections::BTreeSet, fs};

#[derive(Clone, Debug)]
pub enum Action {
    Synchronize,
    /// Fetch current repositories, update changed selections in both scopes, and reconcile visibility.
    Refresh,
    Update(Scope),
    Toggle {
        repo: String,
        name: String,
        scope: Scope,
    },
    ToggleAgent(String),
    /// Explicit install from Find. Adds the repository only after validation.
    Install {
        repo: String,
        name: String,
        scope: Scope,
    },
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub config: Config,
    pub selections: Selections,
    pub disabled: BTreeSet<String>,
    pub inventory: Inventory,
    pub errors: Vec<String>,
    pub changed: usize,
}
pub struct Manager {
    pub locations: Locations,
    // The lock is held for the lifetime of the process, including its worker.
    _lock: fs::File,
}
impl Manager {
    pub fn open(locations: Locations) -> Result<Self> {
        locations.initialize()?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(locations.state.join("manager.lock"))?;
        lock.try_lock_exclusive()
            .map_err(|_| anyhow::anyhow!("Another Skills TUI process is running"))?;
        Ok(Self {
            locations,
            _lock: lock,
        })
    }
    pub fn run(&mut self, action: Action) -> Result<Snapshot> {
        self.run_with_progress(action, |_| {})
    }
    pub fn run_with_progress(
        &mut self,
        action: Action,
        progress: impl FnMut(repository::Progress),
    ) -> Result<Snapshot> {
        let original = fs::read(&self.locations.config)?;
        let mut config = Config::load(&self.locations.config)?;
        let new_repository = if let Action::Install { repo, name, .. } = &action {
            ensure!(files::safe_name(name), "Invalid Skill name");
            if config.repos.contains(repo) {
                None
            } else {
                config.repos.push(repo.clone());
                Some(repo.clone())
            }
        } else {
            None
        };
        // Validate all saved intent before making any filesystem change.
        let mut selections = Selections::load(&self.locations)?;
        let mut disabled = state::load_disabled(&self.locations)?;
        let force = matches!(action, Action::Update(_) | Action::Refresh);
        let inventory = repository::inventory_with_progress(
            &self.locations,
            &config.repos,
            config.cache_expiry_hours,
            force,
            progress,
        );
        ensure!(
            fs::read(&self.locations.config)? == original,
            "Configuration changed during repository checks; retry"
        );
        if let Action::Install { repo, name, .. } = &action {
            ensure!(
                !inventory.stale.contains(repo)
                    && inventory
                        .repos
                        .get(repo)
                        .is_some_and(|skills| skills.iter().any(|skill| skill.name == *name)),
                "Cannot install {name}: repository check failed or Skill is absent. {}",
                inventory
                    .errors
                    .iter()
                    .chain(&inventory.warnings)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
        let mut errors = inventory.errors.clone();
        // Only explicit selections authorize installed content.
        for scope in [Scope::User, Scope::Project] {
            if selections.get(scope, &self.locations.project).is_none() {
                selections.set(scope, &self.locations.project, Vec::new())?;
            }
        }
        if let Action::Toggle { repo, name, scope } = &action {
            ensure!(files::safe_name(name), "Invalid Skill name");
            let mut selected = selections
                .get(*scope, &self.locations.project)
                .cloned()
                .expect("Both selection scopes are initialized");
            if let Some(index) = selected
                .iter()
                .position(|s| s.repo == *repo && s.name == *name)
            {
                selected.remove(index);
            } else {
                ensure!(config.repos.contains(repo), "Repository is not configured");
                ensure!(
                    !inventory.stale.contains(repo)
                        && inventory
                            .repos
                            .get(repo)
                            .is_some_and(|skills| skills.iter().any(|s| s.name == *name)),
                    "Skill is not in the current repository inventory"
                );
                ensure!(
                    !selected.iter().any(|s| s.name == *name),
                    "Another selected repository has this Skill name"
                );
                selected.push(Selection {
                    repo: repo.clone(),
                    name: name.clone(),
                });
            }
            selections.set(*scope, &self.locations.project, selected)?;
        }
        if let Action::Install { repo, name, scope } = &action {
            let mut selected = selections
                .get(*scope, &self.locations.project)
                .cloned()
                .expect("Both selection scopes are initialized");
            ensure!(
                !selected.iter().any(|s| s.name == *name && s.repo != *repo),
                "Another selected repository has this Skill name"
            );
            if !selected.iter().any(|s| s.name == *name && s.repo == *repo) {
                selected.push(Selection {
                    repo: repo.clone(),
                    name: name.clone(),
                });
            }
            selections.set(*scope, &self.locations.project, selected)?;
        }
        if let Action::ToggleAgent(name) = &action {
            ensure!(
                config.agents.iter().any(|a| a.name == *name),
                "Unknown Agent"
            );
            if !disabled.remove(name) {
                disabled.insert(name.clone());
            }
            state::save_disabled(&self.locations, &disabled)?;
        }
        let mut changed = 0;
        // A failed source is unknown, not an authoritative empty inventory.
        for scope in [Scope::User, Scope::Project] {
            let Some(mut selected) = selections.get(scope, &self.locations.project).cloned() else {
                continue;
            };
            selected.retain(|s| {
                config.repos.contains(&s.repo)
                    && (inventory.incomplete.contains(&s.repo)
                        || inventory
                            .repos
                            .get(&s.repo)
                            .is_none_or(|skills| skills.iter().any(|skill| skill.name == s.name)))
            });
            selections.set(scope, &self.locations.project, selected)?;
        }
        if let Some(repo) = new_repository {
            // Find is an explicit configuration change, not routine synchronization.
            let mut document = std::str::from_utf8(&original)?.parse::<toml_edit::DocumentMut>()?;
            let repos = document["repos"]
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("repos must be an array"))?;
            repos.push(repo);
            for value in repos.iter_mut() {
                let decor = value.decor_mut();
                if !decor
                    .prefix()
                    .and_then(|prefix| prefix.as_str())
                    .is_some_and(|prefix| prefix.contains('\n'))
                {
                    decor.set_prefix("\n  ");
                    decor.set_suffix("");
                }
            }
            repos.set_trailing_comma(true);
            if !repos.trailing().as_str().is_some_and(|t| t.contains('\n')) {
                repos.set_trailing("\n");
            }
            ensure!(
                fs::read(&self.locations.config)? == original,
                "Configuration changed during installation; retry"
            );
            files::atomic_write(&self.locations.config, document.to_string().as_bytes())?;
        }
        // Save intent before touching deployed content.
        selections.save(&self.locations)?;
        for scope in [Scope::User, Scope::Project] {
            let Some(selected) = selections.get(scope, &self.locations.project) else {
                continue;
            };
            let shared = self.locations.shared(scope);
            for path in files::entries(&shared)? {
                let name = files::name(&path)?;
                if !selected.iter().any(|s| s.name == name) {
                    let meta = fs::symlink_metadata(&path)?;
                    if meta.is_dir() || meta.file_type().is_symlink() {
                        match files::remove(&path) {
                            Ok(()) => changed += 1,
                            Err(e) => errors.push(format!("{}: {e:#}", path.display())),
                        }
                    }
                }
            }
            for selection in selected {
                // Stale inventory is for browsing, not installation or updates.
                if inventory.stale.contains(&selection.repo) {
                    continue;
                }
                let Some(skill) = inventory
                    .repos
                    .get(&selection.repo)
                    .and_then(|skills| skills.iter().find(|s| s.name == selection.name))
                else {
                    continue;
                };
                let destination = shared.join(&selection.name);
                if matches!(action, Action::Refresh) {
                    match files::refresh_tree(&skill.path, &destination) {
                        Ok(true) => changed += 1,
                        Ok(false) => {}
                        Err(e) => errors.push(format!("{}: {e:#}", destination.display())),
                    }
                } else {
                    let refresh = matches!(action, Action::Update(s) if s == scope);
                    if refresh || !destination.join("SKILL.md").is_file() {
                        match files::replace_tree(&skill.path, &destination, None) {
                            Ok(()) => changed += 1,
                            Err(e) => errors.push(format!("{}: {e:#}", destination.display())),
                        }
                    }
                }
            }
        }
        errors.extend(deployment::synchronize(&config, &disabled, &self.locations));
        Ok(Snapshot {
            config,
            selections,
            disabled,
            inventory,
            errors,
            changed,
        })
    }
}
