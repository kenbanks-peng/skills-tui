//! Native discovery: local paths and cached Git checkouts. No JavaScript runtime.
use crate::{
    config::Locations,
    files::{atomic_write, safe_name},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;
use walkdir::WalkDir;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Skill {
    pub name: String,
    pub path: PathBuf,
    pub description: String,
}
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub repos: BTreeMap<String, Vec<Skill>>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub incomplete: BTreeSet<String>,
    /// Cached content is browse-only and must never authorize mutations.
    pub stale: BTreeSet<String>,
}
#[derive(Deserialize, Serialize)]
struct Stamp {
    repo: String,
    seconds: u64,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn cache_key(value: &str) -> String {
    // Stable FNV-1a, with full repository identity checked in the stamp.
    let hash = value.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}
fn git(args: &[&str], cwd: Option<&Path>) -> Result<()> {
    let mut command = Command::new("git");
    command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes -oConnectTimeout=15")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "http.connectTimeout")
        .env("GIT_CONFIG_VALUE_0", "15")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    // A stalled remote must not block all future synchronization requests.
    let errors = tempfile::NamedTempFile::new()?;
    command.stderr(errors.reopen()?);
    let mut child = command
        .spawn()
        .context("Git is required to read remote repositories")?;
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Git repository check timed out after 90 seconds");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    ensure!(
        status.success(),
        "Git failed: {}",
        fs::read_to_string(errors.path())?.trim()
    );
    Ok(())
}
pub fn checkout(
    locations: &Locations,
    repo: &str,
    expiry_hours: f64,
    force: bool,
) -> Result<PathBuf> {
    if repo.starts_with("file://") {
        return Url::parse(repo)?
            .to_file_path()
            .map_err(|_| anyhow::anyhow!("Invalid file URL"));
    }
    let remote =
        if repo.starts_with("https://") || repo.starts_with("ssh://") || repo.starts_with("git@") {
            repo.to_owned()
        } else {
            let parts: Vec<_> = repo.split('/').collect();
            ensure!(
                parts.len() == 2
                    && parts.iter().all(|s| !s.is_empty()
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)))
                    && !repo.starts_with('-'),
                "Use owner/repo, a Git URL, or a file URL"
            );
            format!("https://github.com/{repo}.git")
        };
    let key = cache_key(repo);
    let path = locations.cache.join(format!("repo-{key}"));
    let stamp_path = locations.cache.join(format!("repo-{key}.json"));
    let stamp: Option<Stamp> = fs::read(&stamp_path)
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok());
    if let Some(stamp) = &stamp {
        ensure!(stamp.repo == repo, "Repository cache key conflict");
    }
    let fresh = stamp.as_ref().is_some_and(|s| {
        now().saturating_sub(s.seconds)
            < Duration::from_secs_f64((expiry_hours * 3600.0).min(315_360_000.0)).as_secs()
    });
    if path.join(".git").is_dir() {
        if !fresh || force {
            // A failed forced check must not leave an apparently fresh stamp:
            // later selection/install actions must recheck, not trust stale data.
            atomic_write(
                &stamp_path,
                &serde_json::to_vec(&Stamp {
                    repo: repo.into(),
                    seconds: 0,
                })?,
            )?;
            git(&["fetch", "--depth", "1", "origin", "HEAD"], Some(&path))?;
            git(&["reset", "--hard", "FETCH_HEAD"], Some(&path))?;
        }
    } else {
        fs::create_dir_all(&locations.cache)?;
        let staging = tempfile::Builder::new()
            .prefix("clone-")
            .tempdir_in(&locations.cache)?;
        let temp = staging.path().join("repository");
        git(
            &[
                "clone",
                "--depth",
                "1",
                "--",
                &remote,
                temp.to_str().context("Invalid cache path")?,
            ],
            None,
        )?;
        fs::rename(temp, &path)?;
    }
    atomic_write(
        &stamp_path,
        &serde_json::to_vec(&Stamp {
            repo: repo.into(),
            seconds: if fresh && !force {
                fs::read(&stamp_path)
                    .ok()
                    .and_then(|s| serde_json::from_slice::<Stamp>(&s).ok())
                    .map_or(now(), |s| s.seconds)
            } else {
                now()
            },
        })?,
    )?;
    Ok(path)
}
#[derive(Deserialize)]
struct Metadata {
    name: Option<String>,
    #[serde(default)]
    description: String,
}
#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub skills: Vec<Skill>,
    pub warnings: Vec<String>,
}
pub fn discover(directory: &Path) -> Result<Discovery> {
    ensure!(
        directory.is_dir(),
        "Repository is not a directory: {}",
        directory.display()
    );
    let mut skills = BTreeMap::<String, Skill>::new();
    let mut warnings = Vec::new();
    let walker = WalkDir::new(directory)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_name().to_string_lossy().starts_with('.')
                    && e.file_name() != "node_modules"
                    && e.file_name() != "target"
        });
    for entry in walker {
        let entry = entry?;
        if entry.file_name() != "SKILL.md" || !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().parent().context("Missing Skill directory")?;
        let text = fs::read_to_string(entry.path())?;
        let (name, description) = match parse_metadata(&text, path) {
            Ok(metadata) => metadata,
            Err(error) => {
                warnings.push(format!("Skipped {}: {error:#}", entry.path().display()));
                continue;
            }
        };
        ensure!(safe_name(&name), "Unsafe Skill name: {name}");
        if let Some(previous) = skills.get(&name) {
            bail!(
                "Duplicate Skill name {name}: {} and {}",
                previous.path.display(),
                path.display()
            );
        }
        skills.insert(
            name.clone(),
            Skill {
                name,
                path: path.to_owned(),
                description,
            },
        );
    }
    Ok(Discovery {
        skills: skills.into_values().collect(),
        warnings,
    })
}
fn parse_metadata(text: &str, path: &Path) -> Result<(String, String)> {
    let fallback = path
        .file_name()
        .context("Missing Skill name")?
        .to_string_lossy()
        .to_string();
    let mut metadata = Metadata {
        name: None,
        description: String::new(),
    };
    if let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    {
        let lines = rest
            .lines()
            .take_while(|line| line.trim() != "---")
            .collect::<Vec<_>>();
        ensure!(
            rest.lines().any(|line| line.trim() == "---"),
            "Unclosed Skill front matter: {}",
            path.display()
        );
        metadata = serde_yaml_ng::from_str(&lines.join("\n"))
            .with_context(|| format!("Invalid Skill front matter: {}", path.display()))?;
    }
    Ok((metadata.name.unwrap_or(fallback), metadata.description))
}
/// Locate existing sources without Git, cache writes, or network access.
fn cached_path(locations: &Locations, repo: &str) -> Option<PathBuf> {
    if repo.starts_with("file://") {
        Url::parse(repo)
            .ok()
            .and_then(|url| url.to_file_path().ok())
    } else {
        let key = cache_key(repo);
        // Do not expose a checkout belonging to a different cache identity.
        let stamp: Stamp = serde_json::from_slice(
            &fs::read(locations.cache.join(format!("repo-{key}.json"))).ok()?,
        )
        .ok()?;
        (stamp.repo == repo).then(|| locations.cache.join(format!("repo-{key}")))
    }
}

/// Read existing sources without Git, cache writes, or network access.
pub fn cached_inventory(locations: &Locations, repos: &[String]) -> Inventory {
    let mut inventory = Inventory::default();
    for repo in repos {
        if let Some(path) = cached_path(locations, repo)
            && let Ok(discovery) = discover(&path)
        {
            inventory.repos.insert(repo.clone(), discovery.skills);
            inventory.stale.insert(repo.clone());
            inventory.incomplete.insert(repo.clone());
        }
    }
    inventory
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub completed: usize,
    pub total: usize,
    /// Repository whose check just completed; absent before checks start.
    pub repo: Option<String>,
}

pub fn inventory(locations: &Locations, repos: &[String], expiry: f64, force: bool) -> Inventory {
    inventory_with_progress(locations, repos, expiry, force, |_| {})
}

/// Fetch at most four repositories concurrently. Results are assembled in config
/// order, and the caller receives progress on its own thread. Deployment stays
/// serialized in Manager, under the process lock.
pub fn inventory_with_progress(
    locations: &Locations,
    repos: &[String],
    expiry: f64,
    force: bool,
    mut progress: impl FnMut(Progress),
) -> Inventory {
    inventory_using(
        repos,
        4,
        &|repo| checkout(locations, repo, expiry, force).and_then(|p| discover(&p)),
        &|repo| cached_path(locations, repo).and_then(|p| discover(&p).ok()),
        &mut progress,
    )
}

fn inventory_using(
    repos: &[String],
    concurrency: usize,
    check: &(impl Fn(&str) -> Result<Discovery> + Sync),
    cached: &impl Fn(&str) -> Option<Discovery>,
    progress: &mut impl FnMut(Progress),
) -> Inventory {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    // Duplicate identities must not fetch/reset the same checkout concurrently.
    let mut seen = BTreeSet::new();
    let repos = repos
        .iter()
        .filter(|r| seen.insert(r.as_str()))
        .collect::<Vec<_>>();
    let total = repos.len();
    progress(Progress {
        completed: 0,
        total,
        repo: None,
    });
    let next = AtomicUsize::new(0);
    let mut results = std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..concurrency.min(total) {
            let tx = tx.clone();
            let repos = &repos;
            let next = &next;
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(repo) = repos.get(index) else { break };
                    if tx.send((index, check(repo))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut results = Vec::with_capacity(total);
        for (index, result) in rx {
            results.push((index, result));
            progress(Progress {
                completed: results.len(),
                total,
                repo: Some(repos[index].to_string()),
            });
        }
        results
    });
    results.sort_by_key(|(index, _)| *index);
    let mut inventory = Inventory::default();
    for (index, result) in results {
        let repo = repos[index];
        match result {
            Ok(discovery) => {
                if !discovery.warnings.is_empty() {
                    inventory.incomplete.insert(repo.clone());
                }
                inventory.warnings.extend(
                    discovery
                        .warnings
                        .into_iter()
                        .map(|warning| format!("{repo}: {warning}")),
                );
                inventory.repos.insert(repo.clone(), discovery.skills);
            }
            Err(e) => {
                inventory.errors.push(format!("{repo}: {e:#}"));
                inventory.incomplete.insert(repo.clone());
                if let Some(discovery) = cached(repo) {
                    inventory.repos.insert(repo.clone(), discovery.skills);
                    inventory.stale.insert(repo.clone());
                    inventory
                        .warnings
                        .push(format!("{repo}: showing stale cached skills (browse only)"));
                }
            }
        }
    }
    inventory
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Scope,
        manager::{Action, Manager},
        state::{Selection, Selections},
    };
    use std::sync::{
        Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn checks_are_bounded_parallel_deduplicated_and_report_progress() {
        let mut repos = (0..9).map(|i| format!("repo-{i}")).collect::<Vec<_>>();
        repos.push("repo-0".into());
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let started = (Mutex::new(0usize), Condvar::new());
        let calls = Mutex::new(Vec::new());
        let mut progress = Vec::new();
        let caller = std::thread::current().id();
        let inventory = inventory_using(
            &repos,
            4,
            &|repo| {
                calls.lock().unwrap().push(repo.to_owned());
                let running = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(running, Ordering::SeqCst);
                assert!(running <= 4);
                // Hold the first wave until all four workers have entered. A timeout
                // reports a failed parallelism assertion instead of hanging the test.
                let count = started.0.lock().unwrap();
                let mut count = count;
                *count += 1;
                started.1.notify_all();
                let (count, timeout) = started
                    .1
                    .wait_timeout_while(count, Duration::from_secs(3), |count| *count < 4)
                    .unwrap();
                assert!(
                    !timeout.timed_out(),
                    "repository checks did not run concurrently"
                );
                drop(count);
                std::thread::sleep(Duration::from_millis(5));
                active.fetch_sub(1, Ordering::SeqCst);
                bail!("failed {repo}")
            },
            &|_| None,
            &mut |event| {
                assert_eq!(std::thread::current().id(), caller);
                progress.push(event);
            },
        );
        assert_eq!(peak.load(Ordering::SeqCst), 4);
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), 9);
        assert_eq!(calls.iter().filter(|repo| *repo == "repo-0").count(), 1);
        assert_eq!(
            progress.iter().map(|p| p.completed).collect::<Vec<_>>(),
            (0..=9).collect::<Vec<_>>()
        );
        assert!(progress.iter().all(|p| p.total == 9));
        assert!(progress[0].repo.is_none());
        assert_eq!(
            inventory.errors,
            (0..9)
                .map(|i| format!("repo-{i}: failed repo-{i}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn empty_inventory_reports_completion_without_workers() {
        let mut progress = Vec::new();
        let result = inventory_using(
            &[],
            4,
            &|_| panic!("unexpected check"),
            &|_| None,
            &mut |p| progress.push(p),
        );
        assert!(result.repos.is_empty());
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].total, 0);
        assert_eq!(progress[0].completed, 0);
    }

    #[test]
    fn cached_identity_must_match_before_browsing() {
        let temp = tempfile::tempdir().unwrap();
        let locations = Locations::new(temp.path().join("home"), temp.path().join("project"));
        locations.initialize().unwrap();
        let repo = "owner/repo";
        let key = cache_key(repo);
        let path = locations.cache.join(format!("repo-{key}/alpha"));
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), "# Alpha").unwrap();
        assert!(
            cached_inventory(&locations, &[repo.into()])
                .repos
                .is_empty()
        );
        let stamp = locations.cache.join(format!("repo-{key}.json"));
        fs::write(
            &stamp,
            serde_json::to_vec(&Stamp {
                repo: "other/repo".into(),
                seconds: now(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(
            cached_inventory(&locations, &[repo.into()])
                .repos
                .is_empty()
        );
        fs::write(
            &stamp,
            serde_json::to_vec(&Stamp {
                repo: repo.into(),
                seconds: now(),
            })
            .unwrap(),
        )
        .unwrap();
        let inventory = cached_inventory(&locations, &[repo.into()]);
        assert_eq!(inventory.repos[repo][0].name, "alpha");
        assert!(inventory.stale.contains(repo));
    }

    #[test]
    fn failed_refresh_keeps_cache_browsable_but_never_authorizes_mutations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let locations = Locations::new(root.join("home"), root.join("project"));
        locations.initialize().unwrap();
        fs::create_dir_all(&locations.project).unwrap();
        let repo = "example/skills";
        fs::write(&locations.config, format!("repos = ['{repo}']\n")).unwrap();
        let key = cache_key(repo);
        let path = locations.cache.join(format!("repo-{key}"));
        // An invalid Git directory makes checks fail locally, without network.
        fs::create_dir_all(path.join(".git")).unwrap();
        for name in ["alpha", "gamma"] {
            fs::create_dir_all(path.join(name)).unwrap();
            fs::write(
                path.join(name).join("SKILL.md"),
                format!("---\nname: {name}\n---\n# Cached content"),
            )
            .unwrap();
        }
        let stamp_path = locations.cache.join(format!("repo-{key}.json"));
        fs::write(
            &stamp_path,
            serde_json::to_vec(&Stamp {
                repo: repo.into(),
                seconds: now(),
            })
            .unwrap(),
        )
        .unwrap();
        let mut selections = Selections::default();
        // beta is absent from the stale cache; its intent must not be pruned.
        for scope in [Scope::User, Scope::Project] {
            selections
                .set(
                    scope,
                    &locations.project,
                    ["alpha", "beta"]
                        .map(|name| Selection {
                            repo: repo.into(),
                            name: name.into(),
                        })
                        .to_vec(),
                )
                .unwrap();
        }
        selections.save(&locations).unwrap();
        let installed = locations.shared(Scope::User).join("alpha");
        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("SKILL.md"), "# Installed content").unwrap();
        let original_state = fs::read(locations.state.join("skill-selections.toml")).unwrap();
        let mut manager = Manager::open(locations.clone()).unwrap();
        let result = manager.run(Action::Refresh).unwrap();
        assert!(!result.errors.is_empty());
        assert!(result.inventory.stale.contains(repo));
        assert_eq!(result.inventory.repos[repo].len(), 2);
        assert_eq!(result.changed, 0);
        assert_eq!(
            fs::read_to_string(installed.join("SKILL.md")).unwrap(),
            "# Installed content"
        );
        assert!(!locations.shared(Scope::Project).join("alpha").exists());
        assert_eq!(
            fs::read(locations.state.join("skill-selections.toml")).unwrap(),
            original_state
        );
        let stamp: Stamp = serde_json::from_slice(&fs::read(&stamp_path).unwrap()).unwrap();
        assert_eq!(
            stamp.seconds, 0,
            "a failed forced check must expire the cache"
        );
        assert!(
            manager
                .run(Action::Install {
                    repo: repo.into(),
                    name: "gamma".into(),
                    scope: Scope::User
                })
                .is_err()
        );
        assert!(
            manager
                .run(Action::Toggle {
                    repo: repo.into(),
                    name: "gamma".into(),
                    scope: Scope::User
                })
                .is_err()
        );
        assert_eq!(
            fs::read(locations.state.join("skill-selections.toml")).unwrap(),
            original_state
        );
        assert!(!locations.shared(Scope::User).join("gamma").exists());
        // Explicit deselection still works, despite a failed repository check.
        let result = manager
            .run(Action::Toggle {
                repo: repo.into(),
                name: "alpha".into(),
                scope: Scope::User,
            })
            .unwrap();
        assert!(!installed.exists());
        assert_eq!(
            result
                .selections
                .get(Scope::User, &locations.project)
                .unwrap()
                .len(),
            1
        );
    }
}
