//! What workit needs from this machine: the programs every agent runs in
//! and as, and a forge token. `workit doctor` lists each; the TUI shows
//! what is wrong before the first Work.

use std::env;

use workit_tui::Problem;

const BWRAP: Problem = Problem { what: "bwrap", fix: "install bubblewrap with your package manager", blocks: true };
const CLAUDE: Problem = Problem { what: "claude", fix: "install Claude Code: npm install -g @anthropic-ai/claude-code", blocks: true };
const TOKEN: Problem = Problem { what: "GitHub or GitLab token", fix: "run `gh auth login` or set GITLAB_TOKEN to watch private repositories", blocks: false };

/// Each need, and whether this machine meets it.
pub fn examine() -> [(Problem, bool); 3] {
    [(BWRAP, on_path("bwrap")), (CLAUDE, on_path("claude")), (TOKEN, workit_forge::signed_in())]
}

/// The needs this machine does not meet.
pub fn problems() -> Vec<Problem> {
    examine().into_iter().filter(|(_, met)| !met).map(|(problem, _)| problem).collect()
}

fn on_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|folder| folder.join(program).is_file()))
}
