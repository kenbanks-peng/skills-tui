use skills_tui::{
    config::{Config, Locations, Mode, Scope},
    deployment, files,
    manager::{Action, Manager},
    repository,
    state::{Selection, Selections},
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

struct Fixture {
    _temp: tempfile::TempDir,
    locations: Locations,
    repo: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // Canonicalize for macOS /var aliases.
        let root = temp.path().canonicalize().unwrap();
        let locations = Locations::new(root.join("home"), root.join("project"));
        fs::create_dir_all(&locations.project).unwrap();
        locations.initialize().unwrap();
        let repo = root.join("repository");
        fs::create_dir(&repo).unwrap();
        let fixture = Self {
            _temp: temp,
            locations,
            repo,
        };
        fixture.configure("");
        fixture
    }
    fn url(&self) -> String {
        url::Url::from_directory_path(&self.repo)
            .unwrap()
            .to_string()
    }
    fn configure(&self, extra: &str) {
        fs::write(
            &self.locations.config,
            format!("repos = [{}]\n{extra}", toml::Value::String(self.url())),
        )
        .unwrap();
    }
    fn skill(&self, name: &str) {
        skill(&self.repo.join(name), name);
    }
    fn shared(&self, scope: Scope, name: &str) -> PathBuf {
        self.locations.shared(scope).join(name)
    }
    fn select(&self, scope: Scope, names: &[&str]) {
        let mut state = Selections::load(&self.locations).unwrap();
        state
            .set(
                scope,
                &self.locations.project,
                names
                    .iter()
                    .map(|name| Selection {
                        repo: self.url(),
                        name: (*name).into(),
                    })
                    .collect(),
            )
            .unwrap();
        state.save(&self.locations).unwrap();
    }
    fn manager(&self) -> Manager {
        Manager::open(self.locations.clone()).unwrap()
    }
}
fn skill(path: &Path, name: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(
        path.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: Test skill\n---\n# {name}\n"),
    )
    .unwrap();
}
#[test]
fn missing_selections_remove_existing_skills_without_adoption() {
    let f = Fixture::new();
    f.skill("alpha");
    for scope in [Scope::User, Scope::Project] {
        skill(&f.shared(scope, "alpha"), "alpha");
    }
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    for scope in [Scope::User, Scope::Project] {
        assert!(
            result
                .selections
                .get(scope, &f.locations.project)
                .unwrap()
                .is_empty()
        );
        assert!(!f.shared(scope, "alpha").exists());
    }
}
#[test]
fn restores_missing_checked_skills_without_changing_configuration() {
    let f = Fixture::new();
    f.skill("alpha");
    f.select(Scope::User, &["alpha"]);
    let original = fs::read(&f.locations.config).unwrap();
    let mut manager = f.manager();
    assert_eq!(manager.run(Action::Synchronize).unwrap().changed, 1);
    fs::remove_dir_all(f.shared(Scope::User, "alpha")).unwrap();
    assert_eq!(manager.run(Action::Synchronize).unwrap().changed, 1);
    assert!(f.shared(Scope::User, "alpha").join("SKILL.md").is_file());
    assert_eq!(fs::read(&f.locations.config).unwrap(), original);
}
#[test]
fn empty_scope_does_not_adopt_and_scopes_are_independent() {
    let f = Fixture::new();
    f.skill("alpha");
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    skill(&f.shared(Scope::Project, "alpha"), "alpha");
    f.select(Scope::User, &[]);
    f.select(Scope::Project, &["alpha"]);
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    assert!(!f.shared(Scope::User, "alpha").exists());
    assert!(f.shared(Scope::Project, "alpha").exists());
    let mut state = Selections::load(&f.locations).unwrap();
    assert!(
        state
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .is_empty()
    );
    state
        .set(Scope::Project, Path::new("/another-project"), Vec::new())
        .unwrap();
    state.save(&f.locations).unwrap();
    manager
        .run(Action::Toggle {
            repo: f.url(),
            name: "alpha".into(),
            scope: Scope::User,
        })
        .unwrap();
    assert!(
        Selections::load(&f.locations)
            .unwrap()
            .get(Scope::Project, Path::new("/another-project"))
            .is_some()
    );
}
#[test]
fn failed_repository_checks_preserve_selections_and_instances() {
    let f = Fixture::new();
    f.select(Scope::User, &["alpha"]);
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    fs::remove_dir(&f.repo).unwrap();
    f.select(Scope::Project, &[]);
    skill(&f.shared(Scope::User, "unchecked"), "unchecked");
    let before = fs::read(f.locations.state.join("skill-selections.toml")).unwrap();
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert!(!result.errors.is_empty());
    assert!(f.shared(Scope::User, "alpha").is_dir());
    assert!(!f.shared(Scope::User, "unchecked").exists());
    assert_eq!(
        fs::read(f.locations.state.join("skill-selections.toml")).unwrap(),
        before
    );
}
#[test]
fn failed_discovery_still_removes_unchecked_skills() {
    let f = Fixture::new();
    skill(&f.shared(Scope::User, "independent"), "independent");
    fs::remove_dir(&f.repo).unwrap();
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert!(!result.errors.is_empty());
    assert!(
        result
            .selections
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .is_empty()
    );
    assert!(!f.shared(Scope::User, "independent").exists());
}
#[test]
fn invalid_state_stops_cleanup() {
    let f = Fixture::new();
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    fs::write(
        f.locations.state.join("skill-selections.toml"),
        "[skills]\nuser = 'wrong'\n",
    )
    .unwrap();
    assert!(f.manager().run(Action::Synchronize).is_err());
    assert!(f.shared(Scope::User, "alpha").is_dir());
}
#[test]
fn invalid_project_state_also_stops_user_cleanup() {
    let f = Fixture::new();
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    fs::write(
        f.locations.state.join("skill-selections.toml"),
        "[skills]\nuser = []\n[skills.projects]\n'/other' = [{repo='x',name='../unsafe'}]\n",
    )
    .unwrap();
    assert!(f.manager().run(Action::Synchronize).is_err());
    assert!(f.shared(Scope::User, "alpha").is_dir());
}
#[test]
fn confirmed_obsolete_skills_are_removed() {
    let f = Fixture::new();
    f.select(Scope::User, &["alpha"]);
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert_eq!(result.changed, 1);
    assert!(
        Selections::load(&f.locations)
            .unwrap()
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .is_empty()
    );
    assert!(!f.shared(Scope::User, "alpha").exists());
}
#[test]
fn toggle_saves_intent_and_update_refreshes_only_requested_scope() {
    let f = Fixture::new();
    f.skill("alpha");
    let mut manager = f.manager();
    for scope in [Scope::User, Scope::Project] {
        let result = manager
            .run(Action::Toggle {
                repo: f.url(),
                name: "alpha".into(),
                scope,
            })
            .unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }
    fs::write(f.repo.join("alpha/SKILL.md"), "# Updated").unwrap();
    manager.run(Action::Update(Scope::User)).unwrap();
    assert_eq!(
        fs::read_to_string(f.shared(Scope::User, "alpha").join("SKILL.md")).unwrap(),
        "# Updated"
    );
    assert_ne!(
        fs::read_to_string(f.shared(Scope::Project, "alpha").join("SKILL.md")).unwrap(),
        "# Updated"
    );
    manager
        .run(Action::Toggle {
            repo: f.url(),
            name: "alpha".into(),
            scope: Scope::User,
        })
        .unwrap();
    assert!(!f.shared(Scope::User, "alpha").exists());
    assert!(f.shared(Scope::Project, "alpha").exists());
}
#[test]
fn duplicate_repository_names_do_not_adopt_unchecked_skills() {
    let f = Fixture::new();
    f.skill("alpha");
    let second = f.repo.parent().unwrap().join("second");
    skill(&second.join("alpha"), "alpha");
    let other = url::Url::from_directory_path(second).unwrap().to_string();
    fs::write(
        &f.locations.config,
        format!(
            "repos = [{}, {}]",
            toml::Value::String(f.url()),
            toml::Value::String(other)
        ),
    )
    .unwrap();
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert!(
        Selections::load(&f.locations)
            .unwrap()
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .is_empty()
    );
    assert!(!f.shared(Scope::User, "alpha").exists());
}
#[test]
fn lock_prevents_two_managers_from_mutating_the_same_state() {
    let f = Fixture::new();
    let _manager = f.manager();
    assert!(Manager::open(f.locations.clone()).is_err());
}
#[test]
fn nested_discovery_reads_yaml_and_rejects_unsafe_names() {
    let f = Fixture::new();
    let nested = f.repo.join("skills/category/alpha");
    skill(&nested, "alpha");
    fs::write(
        nested.join("SKILL.md"),
        "---\nname: alpha\ndescription: >-\n  A multiline\n  description\n---\n",
    )
    .unwrap();
    let skills = repository::discover(&f.repo).unwrap().skills;
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].description, "A multiline description");
    skill(&nested, "../escape");
    assert!(repository::discover(&f.repo).is_err());
}
#[test]
fn duplicate_names_within_a_repository_are_not_authoritative() {
    let f = Fixture::new();
    skill(&f.repo.join("a/alpha"), "alpha");
    skill(&f.repo.join("b/alpha"), "alpha");
    assert!(repository::discover(&f.repo).is_err());
}
#[test]
fn freehand_builtin_paths_work_without_universal_discovery() {
    let f = Fixture::new();
    f.configure("[agents]\nenabled = ['freehand']\n");
    let config = Config::load(&f.locations.config).unwrap();
    let agent = &config.agents[0];
    assert_eq!(agent.display, "Freehand");
    assert_eq!(agent.local, ".freehand/skills/");
    assert_eq!(agent.global, "~/.freehand/skills/");
    assert_eq!(agent.mode, Mode::Symlink);
    for scope in [Scope::User, Scope::Project] {
        skill(&f.shared(scope, "alpha"), "alpha");
    }
    let errors = deployment::synchronize(&config, &BTreeSet::new(), &f.locations);
    assert!(errors.is_empty(), "{errors:?}");
    for scope in [Scope::User, Scope::Project] {
        let destination = f.locations.agent_dir(agent, scope).join("alpha");
        assert_eq!(
            fs::canonicalize(destination).unwrap(),
            fs::canonicalize(f.shared(scope, "alpha")).unwrap()
        );
        assert!(deployment::visible(
            agent,
            &config,
            &f.locations,
            scope,
            "alpha"
        ));
    }
}
#[test]
fn freehand_defaults_link_user_skills_and_discover_shared_project_skills() {
    let f = Fixture::new();
    fs::write(
        &f.locations.config,
        include_str!("../src/default-config.toml"),
    )
    .unwrap();
    let mut config = Config::load(&f.locations.config).unwrap();
    let agent = config
        .agents
        .iter()
        .find(|agent| agent.name == "freehand")
        .expect("Freehand must be enabled by default")
        .clone();
    config.agents = vec![agent.clone()];
    assert!(!config.universal("freehand", Scope::User));
    assert!(config.universal("freehand", Scope::Project));
    for scope in [Scope::User, Scope::Project] {
        skill(&f.shared(scope, "alpha"), "alpha");
    }
    // A shared user skill alone is not visible to Freehand.
    assert!(!deployment::visible(
        &agent,
        &config,
        &f.locations,
        Scope::User,
        "alpha"
    ));
    let errors = deployment::synchronize(&config, &BTreeSet::new(), &f.locations);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        f.locations
            .home
            .join(".freehand/skills/alpha/SKILL.md")
            .is_file()
    );
    assert!(!f.locations.project.join(".freehand/skills").exists());
    for scope in [Scope::User, Scope::Project] {
        assert!(deployment::visible(
            &agent,
            &config,
            &f.locations,
            scope,
            "alpha"
        ));
    }
    let errors =
        deployment::synchronize(&config, &BTreeSet::from(["freehand".into()]), &f.locations);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!deployment::visible(
        &agent,
        &config,
        &f.locations,
        Scope::User,
        "alpha"
    ));
    assert!(deployment::visible(
        &agent,
        &config,
        &f.locations,
        Scope::Project,
        "alpha"
    ));
}
#[test]
fn custom_agent_overrides_builtin_and_copy_mode_wins_over_universal() {
    let f = Fixture::new();
    f.configure("[agents]\nenabled = ['pi']\n[agents.universal]\nboth = ['pi']\n[[custom-agents]]\nname = 'pi'\nlocal = '.portable/skills'\nglobal = '~/.portable/skills'\nmode = 'copy'\n");
    let config = Config::load(&f.locations.config).unwrap();
    assert_eq!(config.agents.len(), 1);
    assert_eq!(config.agents[0].mode, Mode::Copy);
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    assert!(deployment::synchronize(&config, &BTreeSet::new(), &f.locations).is_empty());
    assert!(
        f.locations
            .home
            .join(".portable/skills/alpha/.skills-tui-copy.json")
            .is_file()
    );
}
#[cfg(unix)]
#[test]
fn agent_disable_removes_only_shared_links() {
    let f = Fixture::new();
    f.configure("[agents]\nenabled = ['claude-code']\n");
    let config = Config::load(&f.locations.config).unwrap();
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    let directory = f.locations.home.join(".claude/skills");
    skill(&directory.join("independent"), "independent");
    let outside = f.repo.join("external");
    skill(&outside, "external");
    files::symlink(&outside, &directory.join("external")).unwrap();
    assert!(deployment::synchronize(&config, &BTreeSet::new(), &f.locations).is_empty());
    assert!(
        fs::symlink_metadata(directory.join("alpha"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        deployment::synchronize(
            &config,
            &BTreeSet::from(["claude-code".into()]),
            &f.locations
        )
        .is_empty()
    );
    assert!(!directory.join("alpha").exists());
    assert!(directory.join("independent").is_dir());
    assert!(directory.join("external").is_dir());
}
#[cfg(unix)]
#[test]
fn agent_conflicts_are_preserved_and_reported() {
    let f = Fixture::new();
    f.configure("[agents]\nenabled = ['claude-code']\n");
    let config = Config::load(&f.locations.config).unwrap();
    skill(&f.shared(Scope::User, "alpha"), "alpha");
    let path = f.locations.home.join(".claude/skills/alpha");
    skill(&path, "independent");
    assert!(!deployment::synchronize(&config, &BTreeSet::new(), &f.locations).is_empty());
    assert!(
        fs::read_to_string(path.join("SKILL.md"))
            .unwrap()
            .contains("independent")
    );
}
#[cfg(unix)]
#[test]
fn copies_are_self_contained_and_only_owned_copies_are_removed() {
    let f = Fixture::new();
    f.configure("[[custom-agents]]\nname='portable'\nlocal='.portable/skills'\nglobal='~/.portable/skills'\nmode='copy'\n");
    let config = Config::load(&f.locations.config).unwrap();
    let source = f.shared(Scope::User, "alpha");
    skill(&source, "alpha");
    let asset = f.repo.join("asset");
    fs::write(&asset, "content").unwrap();
    files::symlink(&asset, &source.join("asset")).unwrap();
    let target = f.locations.home.join(".portable/skills");
    skill(&target.join("independent"), "independent");
    assert!(deployment::synchronize(&config, &BTreeSet::new(), &f.locations).is_empty());
    assert!(
        !fs::symlink_metadata(target.join("alpha/asset"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(asset).unwrap();
    assert_eq!(
        fs::read_to_string(target.join("alpha/asset")).unwrap(),
        "content"
    );
    assert!(
        deployment::synchronize(&config, &BTreeSet::from(["portable".into()]), &f.locations)
            .is_empty()
    );
    assert!(!target.join("alpha").exists());
    assert!(target.join("independent").exists());
}
#[test]
fn copy_location_overlap_is_rejected() {
    let f = Fixture::new();
    f.configure("[[custom-agents]]\nname='bad'\nlocal='.agents/skills/nested'\nglobal='~/.agents'\nmode='copy'\n");
    let config = Config::load(&f.locations.config).unwrap();
    assert_eq!(
        deployment::synchronize(&config, &BTreeSet::new(), &f.locations).len(),
        2
    );
}
#[cfg(unix)]
#[test]
fn content_cycles_fail_without_replacing_old_installation() {
    let f = Fixture::new();
    f.skill("alpha");
    let source = f.repo.join("alpha");
    files::symlink(&source, &source.join("cycle")).unwrap();
    let target = f.shared(Scope::User, "alpha");
    skill(&target, "previous");
    assert!(files::replace_tree(&source, &target, None).is_err());
    assert!(
        fs::read_to_string(target.join("SKILL.md"))
            .unwrap()
            .contains("previous")
    );
}
#[cfg(unix)]
#[test]
fn state_files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.select(Scope::User, &[]);
    assert_eq!(
        fs::metadata(f.locations.state.join("skill-selections.toml"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}
#[cfg(unix)]
#[test]
fn cleanup_unlinks_shared_symlinks_without_touching_external_content() {
    let f = Fixture::new();
    f.skill("alpha");
    let outside = f.repo.join("alpha");
    fs::create_dir_all(f.locations.shared(Scope::User)).unwrap();
    files::symlink(&outside, &f.shared(Scope::User, "alpha")).unwrap();
    f.select(Scope::User, &[]);
    f.manager().run(Action::Synchronize).unwrap();
    assert!(!f.shared(Scope::User, "alpha").exists());
    assert!(outside.join("SKILL.md").is_file());
}

#[test]
fn catalog_install_adds_repository_and_only_the_chosen_skill_idempotently() {
    let f = Fixture::new();
    f.skill("alpha");
    f.skill("beta");
    let config = "# Keep my settings\nrepos = [] # repositories\n[agents]\nenabled = [\"pi\"]\n";
    fs::write(&f.locations.config, config).unwrap();
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let action = Action::Install {
        repo: f.url(),
        name: "alpha".into(),
        scope: Scope::Project,
    };
    let snapshot = manager.run(action.clone()).unwrap();
    assert!(snapshot.errors.is_empty(), "{:?}", snapshot.errors);
    assert!(f.shared(Scope::Project, "alpha").join("SKILL.md").is_file());
    assert!(!f.shared(Scope::Project, "beta").exists());
    assert!(!f.shared(Scope::User, "alpha").exists());
    assert_eq!(snapshot.config.repos, vec![f.url()]);
    let saved = fs::read_to_string(&f.locations.config).unwrap();
    assert!(saved.contains("# Keep my settings"));
    assert!(saved.contains(&format!(
        "repos = [\n  {},\n] # repositories",
        toml::Value::String(f.url())
    )));
    let snapshot = manager.run(action).unwrap();
    assert!(snapshot.errors.is_empty());
    assert_eq!(
        snapshot
            .selections
            .get(Scope::Project, &f.locations.project)
            .unwrap()
            .len(),
        1
    );
    assert!(f.shared(Scope::Project, "alpha").is_dir());
    assert_eq!(fs::read_to_string(&f.locations.config).unwrap(), saved);
}

#[test]
fn failed_catalog_install_does_not_change_configuration_or_selections() {
    let f = Fixture::new();
    fs::write(&f.locations.config, "repos = []\n").unwrap();
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let original_config = fs::read(&f.locations.config).unwrap();
    let original_selections = fs::read(f.locations.state.join("skill-selections.toml")).unwrap();
    assert!(
        manager
            .run(Action::Install {
                repo: f.url(),
                name: "absent".into(),
                scope: Scope::User
            })
            .is_err()
    );
    assert_eq!(fs::read(&f.locations.config).unwrap(), original_config);
    assert_eq!(
        fs::read(f.locations.state.join("skill-selections.toml")).unwrap(),
        original_selections
    );
}

#[test]
fn catalog_install_does_not_replace_a_skill_selected_from_another_repository() {
    let f = Fixture::new();
    f.skill("alpha");
    f.select(Scope::User, &["alpha"]);
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let other = f.repo.parent().unwrap().join("other-repository");
    skill(&other.join("alpha"), "alpha");
    let repo = url::Url::from_directory_path(other).unwrap().to_string();
    let original_config = fs::read(&f.locations.config).unwrap();
    let original_content = fs::read(f.shared(Scope::User, "alpha").join("SKILL.md")).unwrap();
    let error = manager
        .run(Action::Install {
            repo,
            name: "alpha".into(),
            scope: Scope::User,
        })
        .unwrap_err();
    assert!(error.to_string().contains("Another selected repository"));
    assert_eq!(fs::read(&f.locations.config).unwrap(), original_config);
    assert_eq!(
        fs::read(f.shared(Scope::User, "alpha").join("SKILL.md")).unwrap(),
        original_content
    );
    assert_eq!(
        Selections::load(&f.locations)
            .unwrap()
            .get(Scope::User, &f.locations.project)
            .unwrap()[0]
            .repo,
        f.url()
    );
}

#[test]
fn refresh_combines_update_and_synchronization_for_both_scopes() {
    let f = Fixture::new();
    f.skill("alpha");
    f.skill("beta");
    for scope in [Scope::User, Scope::Project] {
        f.select(scope, &["alpha"]);
    }
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    fs::write(f.repo.join("alpha/SKILL.md"), "# Updated at startup").unwrap();
    fs::write(f.repo.join("alpha/extra.txt"), "new content").unwrap();
    let result = manager.run(Action::Refresh).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.changed, 2);
    for scope in [Scope::User, Scope::Project] {
        assert_eq!(
            fs::read_to_string(f.shared(scope, "alpha").join("SKILL.md")).unwrap(),
            "# Updated at startup"
        );
        assert_eq!(
            fs::read_to_string(f.shared(scope, "alpha").join("extra.txt")).unwrap(),
            "new content"
        );
        assert!(!f.shared(scope, "beta").exists());
    }
    let installed = f.shared(Scope::User, "alpha").join("SKILL.md");
    let modified = fs::metadata(&installed).unwrap().modified().unwrap();
    assert_eq!(manager.run(Action::Refresh).unwrap().changed, 0);
    assert_eq!(
        fs::metadata(installed).unwrap().modified().unwrap(),
        modified
    );
    // Supporting-file changes must update even when SKILL.md is unchanged.
    fs::write(f.repo.join("alpha/extra.txt"), "changed asset").unwrap();
    assert_eq!(manager.run(Action::Refresh).unwrap().changed, 2);
    assert_eq!(
        fs::read_to_string(f.shared(Scope::User, "alpha").join("extra.txt")).unwrap(),
        "changed asset"
    );
}

#[test]
fn refresh_preserves_installed_content_when_repository_check_fails() {
    let f = Fixture::new();
    f.skill("alpha");
    f.select(Scope::User, &["alpha"]);
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let original = fs::read(f.shared(Scope::User, "alpha").join("SKILL.md")).unwrap();
    fs::rename(&f.repo, f.repo.with_extension("unavailable")).unwrap();
    let result = manager.run(Action::Refresh).unwrap();
    assert!(!result.errors.is_empty());
    assert_eq!(
        fs::read(f.shared(Scope::User, "alpha").join("SKILL.md")).unwrap(),
        original
    );
    assert_eq!(
        result
            .selections
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .len(),
        1
    );
}

#[cfg(unix)]
#[test]
fn refresh_rejects_cyclic_content_without_replacing_the_installed_skill() {
    let f = Fixture::new();
    f.skill("alpha");
    f.select(Scope::User, &["alpha"]);
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let installed = f.shared(Scope::User, "alpha");
    let original = fs::read(installed.join("SKILL.md")).unwrap();
    std::os::unix::fs::symlink(f.repo.join("alpha"), f.repo.join("alpha/cycle")).unwrap();
    let result = manager.run(Action::Refresh).unwrap();
    assert!(result.errors.iter().any(|error| error.contains("cycle")));
    assert_eq!(fs::read(installed.join("SKILL.md")).unwrap(), original);
    assert!(!installed.join("cycle").exists());
}

#[test]
fn malformed_metadata_is_skipped_without_losing_valid_skills() {
    for malformed in [
        "---\nname: [broken\n---\n",
        "---\nname: broken\ndescription: [not, text]\n---\n",
        "---\nname: broken\n",
    ] {
        let f = Fixture::new();
        f.skill("alpha");
        f.skill("broken");
        fs::write(f.repo.join("broken/SKILL.md"), malformed).unwrap();
        let discovery = repository::discover(&f.repo).unwrap();
        assert_eq!(discovery.skills.len(), 1);
        assert_eq!(discovery.skills[0].name, "alpha");
        assert_eq!(discovery.warnings.len(), 1);
        assert!(discovery.warnings[0].contains(f.repo.join("broken/SKILL.md").to_str().unwrap()));
        f.select(Scope::User, &["alpha"]);
        let result = f.manager().run(Action::Synchronize).unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.inventory.warnings.len(), 1);
        assert!(f.shared(Scope::User, "alpha").join("SKILL.md").exists());
    }
}

#[test]
fn incomplete_discovery_preserves_installed_selections_and_refreshes_valid_skills() {
    let f = Fixture::new();
    f.skill("alpha");
    f.skill("broken");
    f.select(Scope::User, &["alpha", "broken"]);
    let mut manager = f.manager();
    manager.run(Action::Synchronize).unwrap();
    let installed = f.shared(Scope::User, "broken").join("SKILL.md");
    let original = fs::read(&installed).unwrap();
    fs::write(f.repo.join("broken/SKILL.md"), "---\nname: [broken\n---\n").unwrap();
    fs::write(
        f.repo.join("alpha/SKILL.md"),
        "---\nname: alpha\ndescription: Updated\n---\n",
    )
    .unwrap();
    let result = manager.run(Action::Refresh).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.inventory.warnings.len(), 1);
    assert_eq!(
        result
            .selections
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(fs::read(&installed).unwrap(), original);
    assert!(
        fs::read_to_string(f.shared(Scope::User, "alpha").join("SKILL.md"))
            .unwrap()
            .contains("Updated")
    );
    // Once discovery is complete again, genuinely removed skills can be pruned.
    fs::remove_dir_all(f.repo.join("broken")).unwrap();
    let result = manager.run(Action::Synchronize).unwrap();
    assert!(result.inventory.warnings.is_empty());
    assert!(!installed.exists());
}

#[test]
fn incomplete_discovery_removes_unchecked_skills() {
    let f = Fixture::new();
    f.skill("alpha");
    f.skill("broken");
    skill(&f.shared(Scope::User, "broken"), "broken");
    fs::write(f.repo.join("broken/SKILL.md"), "---\nname: [broken\n---\n").unwrap();
    let result = f.manager().run(Action::Synchronize).unwrap();
    assert!(
        result
            .selections
            .get(Scope::User, &f.locations.project)
            .unwrap()
            .is_empty()
    );
    assert!(!f.shared(Scope::User, "broken").exists());
}

#[cfg(unix)]
#[test]
fn unchanged_owned_copies_preserve_identity_and_changed_content_is_replaced() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let f = Fixture::new();
    f.configure("[[custom-agents]]\nname='portable'\nlocal='.portable/skills'\nglobal='~/.portable/skills'\nmode='copy'\n");
    let config = Config::load(&f.locations.config).unwrap();
    let source = f.shared(Scope::User, "alpha");
    skill(&source, "alpha");
    let target = f.locations.home.join(".portable/skills/alpha");
    let sync = || {
        let errors = deployment::synchronize(&config, &BTreeSet::new(), &f.locations);
        assert!(errors.is_empty(), "{errors:?}");
    };
    sync();
    let before = [
        target.clone(),
        target.join("SKILL.md"),
        target.join(".skills-tui-copy.json"),
    ]
    .map(|path| fs::metadata(path).unwrap());
    sync();
    for (path, before) in [
        target.clone(),
        target.join("SKILL.md"),
        target.join(".skills-tui-copy.json"),
    ]
    .iter()
    .zip(&before)
    {
        let after = fs::metadata(path).unwrap();
        assert_eq!(before.ino(), after.ino());
        assert_eq!(before.mtime(), after.mtime());
        assert_eq!(before.mtime_nsec(), after.mtime_nsec());
    }
    fs::write(source.join("SKILL.md"), "# Updated content").unwrap();
    sync();
    assert_eq!(
        fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "# Updated content"
    );
    fs::set_permissions(source.join("SKILL.md"), fs::Permissions::from_mode(0o755)).unwrap();
    sync();
    assert_eq!(
        fs::metadata(target.join("SKILL.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    // A matching, valid marker with different bytes is normalized exactly once.
    let marker = target.join(".skills-tui-copy.json");
    let canonical_marker = fs::read(&marker).unwrap();
    let ownership: serde_json::Value = serde_json::from_slice(&canonical_marker).unwrap();
    fs::write(&marker, serde_json::to_string_pretty(&ownership).unwrap()).unwrap();
    sync();
    assert_eq!(fs::read(&marker).unwrap(), canonical_marker);
    let before = fs::metadata(&marker).unwrap();
    sync();
    assert_eq!(before.ino(), fs::metadata(&marker).unwrap().ino());
}
