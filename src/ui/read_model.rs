//! Build installed rows and visibility once per snapshot, on the manager worker.
use super::Row;
use crate::{
    config::{Locations, Scope},
    deployment, files,
    manager::Snapshot,
};
use anyhow::Result;
use std::collections::BTreeSet;

pub(super) struct ReadModel {
    pub snapshot: Snapshot,
    pub installed: [Vec<Row>; 2],
}
impl ReadModel {
    pub fn build(locations: &Locations, mut snapshot: Snapshot) -> Self {
        let installed = [Scope::User, Scope::Project].map(|scope| {
            match installed_rows(locations, &snapshot, scope) {
                Ok(rows) => rows,
                Err(error) => {
                    snapshot
                        .errors
                        .push(format!("Installed view ({}): {error:#}", scope.label()));
                    Vec::new()
                }
            }
        });
        Self {
            snapshot,
            installed,
        }
    }
}
fn installed_rows(locations: &Locations, snapshot: &Snapshot, scope: Scope) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for path in files::entries(&locations.shared(scope))? {
        if !path.join("SKILL.md").is_file() {
            continue;
        }
        let name = files::name(&path)?;
        let repo = snapshot
            .selections
            .get(scope, &locations.project)
            .and_then(|values| values.iter().find(|s| s.name == name))
            .map(|s| s.repo.clone())
            .unwrap_or_default();
        let visible = snapshot
            .config
            .agents
            .iter()
            .filter(|agent| deployment::visible(agent, &snapshot.config, locations, scope, &name))
            .map(|agent| agent.name.clone())
            .collect::<BTreeSet<_>>();
        rows.push(Row {
            name,
            repo,
            path,
            description: String::new(),
            visible,
        });
    }
    Ok(rows)
}
