## Project Guidelines

- Do not call the task done until it is fully complete and tested.
- Done means installed and running on every device it affects, the Mac and Linux, and checked in the installed app.
  Code that is only written, pushed or tested in a browser is not done. PJ verifies on the installed app.
- Never build a feature or fix in the main thread. Subagents build, test and install it. The main thread only plans,
  briefs them, checks their result and reports to PJ.
- Install work in progress from a source build. Never cut a release to install it.
- Release only after every known problem is fixed, PJ has checked the installed build and a review has passed.
- Do not dismiss bug as a pre-existing" issue even if it was present before your change. It does not matter, it's still your responsibility to fix it. When you see a bug, fix it. Don't ignore it.
- Do not write too much to readme, just project info and install command. Keep it simple and to the point.
- Never leave anything lingering. Every change, dirty file and untracked file in every repo you touch is resolved
  before you stop: commit and push it, revert it, or delete it. If it needs a decision, discuss it, then finish it.
- A message with a question in it gets an answer only. Never act on it until I confirm.
- Ask before any delete, archive or removal, every time. A blanket "yes" or "stop asking" never covers deletions.
- Agent rules go in `AGENTS.md`, never `CLAUDE.md`.
- The Linux machine is a server with no UI. Anything UI, such as the app, popups and password dialogs, is for the Mac only.
  Never propose, build or test UI for Linux. Sudo there asks for no password.
- The Mac reaches the Linux machine, never the reverse. Never build anything that needs Linux to connect to the Mac.
  PJ grants that access for a short time when needed.
- Run `wsctl apply` from your own shell. It opens its own password popup. Never open a Rex pane, tab or terminal for it.
- Get an Opus 5.6 agent at low effort to review all development work before you call it done. During long work, get one every 2 hours too.
- All work is reproducible and program-driven: the result comes from committed code, Nix configuration or CI that can
  run again on a fresh machine. This includes credentials, CI secrets, signing, permissions and cleanup.
- Before you update an app that controls the keyboard, network, login or display, say what can break and get a separate yes. Update it alone, then check that it works before you do anything else.
- Never do a one-time manual step or leave hand-made state, unless I explicitly ask for a one-time step.

## Coding Guidelines

  - Keep code simple and easy to read.
  - No code comments. Make the code explain itself through clear names, small functions and
    simple structure. A comment is allowed only when the code cannot say it, such as a
    `SAFETY:` note on `unsafe` or a non-obvious OS quirk, and then one short line.
  - No doc comments that restate what the name already says.
  - Tests matter as much as code. Write a test only when it guards real behaviour that could
    break; never a test that restates the implementation, checks a trivial parse or exists for
    coverage. Every test must earn its place.
  - No hard-coded paths for specific applications or for one person's folder layout. wsctl is a
    generic tool; derive locations from OS conventions, XDG, app bundle metadata and the Nix
    configuration.

## Git Branch Rules

  - Always commit and push to `main`. Do not create a new branch for work, and do not
    suggest one.
  - No slashes in branch names (e.g., use `fix-something` not `fix/something`).

## Git Commit Rules

  - Commit after every small, atomic change. Each commit should touch 1-3 files max.
  - Use conventional commit format: `feat|fix|refactor|docs|test|chore|ci(scope): message`
  - Never use `git add .` or `git add -A`. Always stage specific files by name.
  - Keep commits small: aim for under 20 lines changed per commit.
  - Don't batch multiple unrelated changes into one commit.
  - Commit early and often — a working 5-line change is better than a pending 200-line change.

