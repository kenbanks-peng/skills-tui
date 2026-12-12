# skills-tui

A native Rust terminal UI to inspect and manage agent skills.

- Browse configured repositories and preview Skill definitions.
- Inspect Installed Skills and their Agent Visibility; Enter removes a selected Skill.
- Search the skills.sh catalog; Enter installs a result or removes it when already selected.
- Save Skill Selections in User Scope or Project Scope.
- Restore missing selections and manage Agent Visibility through links or portable copies.
- Apply repository updates without blocking the interface.

## Install and run

Install [Rust](https://rustup.rs/) and Git, then run:

```sh
git clone https://github.com/kenbanks-peng/skills-tui
cd skills-tui
cargo install --path .
skills-tui
```

Run from the project directory to manage its Project Scope. For development,
use `cargo run`. No JavaScript runtime is required.

Use `skills-tui --sync` to synchronize without opening the interface.
Use `cargo test --locked` to run isolated tests. Before submitting changes, run
`cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`.
CI runs these checks and the tests on Linux and macOS.

## Find

Select **Find**, type a query, and press Enter. Press Tab to select a result,
then Enter to install it in the current Install Scope. Use `g` in the results
panel to change scope. Esc cancels a search or returns to the query.

Results show repositories and install counts. Installation checks the repository,
adds it to config if needed, and selects only the chosen Skill. Agent settings
control deployment. No Node.js, Bun, or external skills CLI is needed.

## Configuration

The first run creates `~/.config/skills-tui/config.toml`. Configure repository
identifiers (`owner/repo`), Git URLs, or local `file:///` URLs.
Remote repositories use cached Git checkouts; local repositories are read directly.
The default cache expiry is 24 hours. Startup and manual refresh fetch the latest
remote content regardless of cache age. Up to four repositories are checked at
once, with progress shown in the interface. Failed checks keep cached skills
browsable, labeled **stale** and **browse only**; stale data never authorizes
installation, updates, or automatic removal of selections.

```toml
repos = ["anthropics/skills", "file:///path/to/skills"]
cache_expiry_hours = 24

[agents]
enabled = ["claude-code", "codex", "freehand", "pi"]

[agents.universal]
both = ["codex", "pi"]
local = ["freehand"]

[[custom-agents]]
name = "portable"
display = "Portable Agent"
local = ".portable/skills"
global = "~/.config/portable/skills"
mode = "copy" # Default: "symlink"
```

Freehand is enabled in new configurations. For an existing config, add `"freehand"`
to `[agents].enabled` and `[agents.universal].local`. User Scope skills are linked
into `~/.freehand/skills`; Project Scope skills are discovered directly from
`<project>/.agents/skills`. The built-in project-specific path is
`<project>/.freehand/skills` when universal discovery is not configured. Freehand
does not discover the shared `~/.agents/skills` user location directly.

Skill Selections are stored in
`~/.local/state/skills-tui/skill-selections.toml`, separate from config.
When the TUI opens, one background operation fetches repositories, updates changed
selected Skills in User Scope and the current Project Scope, and synchronizes
Agent Visibility. Failed repository checks preserve checked Skills. There are
no periodic checks. Explicit installation and setting changes still synchronize
their results; press `r` for another combined update and synchronization.
The shared `~/.agents/skills` and `<project>/.agents/skills` locations are managed:
only checked Skills may remain there. Missing selections mean nothing is checked;
existing Skills are never automatically selected. Do not store independent skills there.

Copy mode creates self-contained Skill Instances. It preserves unrelated entries
and removes only copies with a matching ownership marker. Unchanged owned copies
retain their file identities and timestamps during synchronization.

Previews load in the background and are cached; installed rows and visibility are
captured per synchronization. Press `r` to pick up external edits. The footer
keeps sync feedback separate from **Diagnostics**, with yellow warning counts
and red error counts. Press `e` outside text fields for full details; use arrows,
Page Up/Page Down, or Home/End to scroll and Esc or `e` to close. The shortcut
hint is hidden while typing in the filter or Find query.
See [selection and synchronization](docs/skill-link-reconciliation.md).

## Keys

| Key | Action |
|---|---|
| Tab, Shift+Tab, Left, Right | Change panel |
| Up, Down | Move through a list |
| Enter, Space | Select or toggle in repository and settings panels |
| s | Show only enabled skills in View by repo (toggle) |
| g | Change Install Scope |
| / | Focus the filter, or the Find query from results |
| Page Up, Page Down | Scroll the preview or move through Find results |
| r | Fetch updates and synchronize both scopes outside text fields |
| e outside text fields | Open diagnostics |
| Esc | Clear the filter, then quit |
| q, Ctrl+C | Quit outside text fields; Ctrl+C always quits |

Agents that discover shared locations directly retain Agent Visibility even
when their checkbox is cleared.

## License

MIT
