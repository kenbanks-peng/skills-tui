# Skill selection and synchronization

## Saved intent and scopes

Selections live in `~/.local/state/skills-tui/skill-selections.toml`, not in
configuration. Each selection identifies a repository and skill name. User Scope
and each canonical project directory have independent selections. Two
repositories cannot select the same skill name in one scope.

The shared locations are managed exclusively by Skills TUI:

- User Scope: `~/.agents/skills`
- Project Scope: `<project>/.agents/skills`

Missing selections mean nothing is selected. Existing directories and links in
these locations are **not adopted**. Synchronization removes unselected directories
and links, including when selections are missing. Never keep independent skills
there. Invalid saved selection state stops synchronization before cleanup.

## Repository checks and cache

Remote repositories use shallow cached Git checkouts; `file:///` repositories are
read directly. Up to four repositories are checked concurrently. Configuration
order determines the order of collected errors and warnings, regardless of check
completion order. The UI reports completed checks while browsing stays available.
Deployment remains serialized under a process-wide state lock.

Startup and `r` fetch current repository content and refresh selected instances
in both scopes, replacing only changed materialized content. There are no
periodic checks. `--sync` restores missing selected instances and synchronizes
agent visibility, using the configured cache expiry; it does not force an update
of already installed instances.

Failed checks are not authoritative empty inventories: selected instances and
saved selections are preserved. Valid skills from an incomplete discovery can
still be updated, but skipped skills do not authorize pruning selections.
Unselected shared instances are still removed. Removing a repository from config
or a successful check confirming that a skill is gone removes its selection and
instance.

When a remote check fails, an existing valid cache is shown as **stale** and
**browse only**. It can be filtered and previewed, but cannot authorize new
selections, installation, restoration, updates, or automatic selection pruning.
An explicit deselection still takes effect. A subsequent successful check returns
the repository to normal operation. The initial read-only startup snapshot also
shows cached content as stale until checks complete.

## Agent visibility

Symlink mode creates links from each enabled agent's configured location to the
shared instances. Unrelated entries are preserved and reported as conflicts.
Cleanup removes only links identified as pointing into the managed shared
location; it does not recurse through them. Disabling an agent does not remove
links from a location still used by another enabled agent.

Universal agents discover shared locations directly, so unchecking one cannot
hide shared instances from it. Copy mode overrides universal discovery handling
and requires a location that does not overlap the shared location.

Copy mode dereferences content symlinks into a standalone tree and rejects cycles
and special files. An ownership marker, `.skills-tui-copy.json`, records the
shared source. Only copies with a matching marker may be replaced or removed;
unrelated entries are preserved. Repeated synchronization preserves unchanged
copies, including their timestamps and file identities. Content, permissions,
and the ownership marker participate in the comparison. Changed trees are built
and validated in staging before replacing the old tree, with rollback on a failed
replacement.

## UI reads and troubleshooting

Installed rows and agent visibility are captured on the background manager worker
for each snapshot. Drawing uses that read model, not live filesystem scans.
Skill previews are loaded on a separate reader and cached by path (up to 64
entries, with a 256 KiB read limit per file). Completed synchronization invalidates
the cache, and late replies from older snapshots are ignored. Press `r` to
incorporate external edits; there is no filesystem watcher.

Press **e** outside text fields to open diagnostics. The panel
retains the full errors and warnings from the latest operation, including
repository sources and available agent/scope/path context. Use Up/Down,
Page Up/Page Down, or Home/End to scroll. Esc or `e` closes the panel without
quitting or clearing the filter. The summary remains visible while details scroll.
The footer separates operation feedback from a right-aligned Diagnostics action
and severity-colored counts, omitting zero counts and using singular labels for
one error or warning. The `e` hint is hidden in text fields, where it types normally.
Fatal operation failures are included in the error count and retained alongside
the last snapshot's diagnostics until a new snapshot arrives.
