# musicgraph — instructions for implementation agents

musicgraph is a terminal "microscope for songs", written entirely in Rust. It is
built step by step from the plans in `plans/`.

## Branches and environments

| Branch | Role | What goes in | Who merges |
|---|---|---|---|
| `main` | production | only tested, verified increments, arriving as a pull request from `develop`; every merge is a release | the human |
| `develop` | staging | pull requests from `feature/*` and `bugfix/*` branches | the human |
| `feature/NN-slug` | one plan step | your work on step NN, branched from `develop` | — |
| `bugfix/slug` | one bug fix | a fix with a regression test, branched from `develop` | — |

```text
feature/NN-slug ─┐
                 ├─ pull request ─► develop ─ pull request ("Release vX.Y.Z") ─► main ─► tag + GitHub Release
bugfix/slug ─────┘
```

- Always branch from an up-to-date `develop`. A step counts as done for other
  steps once it is merged into `develop`.
- You open pull requests. You never merge them, and you never commit or push
  directly to `develop` or `main`.
- Nothing reaches `main` except a pull request from `develop`.

## What you may be asked to do

| Request | What to do |
|---|---|
| "Implement step NN" | follow "Implementing a step" |
| "Fix: …" or a bug report | follow "Fixing a bug" |
| "Prepare release vX.Y.Z" | follow "Preparing a release" |
| what is done, what was last, what is next | follow "Progress questions" |

If you are asked to implement something that is neither a plan step nor a bug
fix, ask which step it belongs to. Do not pick a step yourself and do not work
on more than one.

## Progress questions

Do not implement anything. Run `plans/status.sh` and answer from its output:

- It lists every step with its status, what each unfinished step is waiting
  on, which steps are ready to start now, open pull requests, the latest
  commits on `develop`, how far `develop` is ahead of `main`, and the latest
  release.
- For "what was implemented last", also read the "Decisions" section of the
  most recently finished step file; it records what was chosen and why.
- The step files are the single source of truth. Do not keep a separate
  progress list anywhere.

## Implementing a step

1. Read `plans/PLAN.md` in full. It is the shared contract: product, crate
   layout, data types, the rules in section 7, the testing layers in section
   12 and the branch and release model in section 13.
2. Read your step file, `plans/steps/NN-*.md`. Do only what it describes.
3. Check that every step under "Depends on" has `Status: done` in its own file
   on `develop`. If one does not, stop and tell the user.
4. Check you are on a branch named `feature/NN-slug` that was created from
   `develop`. If you are on `develop` or `main`, stop and tell the user.
5. Set `Status:` in your step file to `in progress`.
6. Implement the tasks. Edit only the paths listed under "Owns".
7. Verify, in this order:
   - every item under "Acceptance" passes;
   - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
     and `cargo test --workspace` are clean;
   - everything under "End-to-end" in your step file is done: the harness
     tests are written and pass, and you ran the real program in tmux and
     looked at the screen (see below).
8. Fill in "Decisions" in your step file, set `Status: done`, and commit.
9. Push your branch and open a pull request into `develop`:
   ```bash
   git push -u origin feature/NN-slug
   gh pr create --base develop --label enhancement \
     --title "Step NN: <step title>" --body "<see below>"
   gh pr checks --watch
   ```
   If a check fails, read `gh run view <id> --log-failed`, fix, and push again.
   You are not done until every check is green.
10. Report to the user: the pull request link, what passed, what you saw in
    tmux, what you could not verify, and anything that needs a human to check
    by ear or by eye before merging.

Pull request body: what the step delivers; the acceptance items and their
result; what you observed in tmux; contract changes, if any; a checklist of
manual checks for the human. The title becomes a line in the release notes, so
write it for a reader who has not seen the plan.

## Fixing a bug

1. Branch from `develop`: `bugfix/<short-slug>`, for example
   `bugfix/cursor-drifts-after-seek`.
2. First write a test that fails because of the bug, at the lowest testing
   layer that can show it. Then fix it. Keep the change as small as the fix
   allows; a bug fix may touch any file it needs, but must not add features.
3. Run the same verification as for a step, including a tmux run when the bug
   was visible on screen.
4. Add a line under "Decisions" in the step file that owns the fixed code:
   what was wrong and which test now covers it.
5. Push and open a pull request into `develop` with `--label bug` and the
   title `Fix: <what was wrong, in plain words>`. Wait for green checks and
   report as above.

## Preparing a release

A release is a merge of `develop` into `main`. Releases follow the milestones
in `plans/PLAN.md` section 13. Only do this when the user asks.

1. Confirm `develop` is ready: `plans/status.sh` shows the milestone's steps
   done, the latest CI run on `develop` is green, and no open pull request is
   meant for this release. If not, stop and say what is missing.
2. On `feature/release-vX.Y.Z`, raise the workspace version in the root
   `Cargo.toml` (and the lock file). Open a pull request into `develop` titled
   `Release vX.Y.Z: version`. Stop here until the user has merged it.
3. Open a pull request from `develop` into `main` titled `Release vX.Y.Z`.
   Body: the steps and fixes included, the verification evidence, and the
   manual checklist for the human (listening and visual checks). Wait for
   green checks. Do not merge it.
4. When the user merges it, the release workflow creates the tag and the
   GitHub Release. If asked, confirm with `gh release view vX.Y.Z`.

## Rules

- No Python, at build time or run time. No FFmpeg. Rust crates and ONNX Runtime
  only.
- Push only your own `feature/*` or `bugfix/*` branch. Never commit to, merge
  into or push `develop` or `main`. Never force-push. Never merge or close a
  pull request, never create tags or releases by hand. If a push or a `gh`
  command fails for authentication reasons, stop and tell the user.
- Stay inside "Owns" when implementing a step. If you need something
  elsewhere, wrap it in your own code.
- Shared types and signatures (PLAN.md section 4) are frozen. If one must
  change, make the smallest additive change, record it under a "Contract
  changes" heading in your step file and in PLAN.md section 4 in the same
  commit, and call it out in the pull request.
- Do not pin crate versions or GitHub Action versions from memory. Add crates
  with `cargo add` and read current documentation.
- No `unwrap` or `expect` on file, device, network or model paths.
- Never commit audio or model files. The repository is public. Tests that need
  audio generate it with `mg-core::testsignal`. Tests that need the model or a
  real recording are marked `#[ignore]` so CI skips them.
- If an acceptance item cannot be met, do not loosen it silently. Say so in
  "Decisions" and in the pull request.
- If you find a problem in another step's code while implementing a step, do
  not fix it there. Note it in that step's file under "Decisions" and tell the
  user; it becomes a `bugfix/` branch.

## Running the real program in tmux

You cannot see a terminal, but you can read one. For any step with an
"End-to-end" section, run the real binary and read the screen before you
report. Use a session name unique to your step so parallel agents do not
collide, and kill only your own session.

```bash
cargo build --release -p musicgraph
tmux new-session -d -s mg-NN -x 160 -y 45 \
  "COLORTERM=truecolor target/release/musicgraph --no-audio '<file>'; echo \"exit=\$?\"; sleep 20"

# wait for the screen instead of sleeping blindly
for i in $(seq 1 50); do tmux capture-pane -t mg-NN -p | grep -q '<expected text>' && break; sleep 0.2; done

tmux send-keys -t mg-NN Space        # also: Left Right Up Down Tab Escape, or literal keys like m s 1 2 3 q
tmux capture-pane -t mg-NN -p        # the screen as text
tmux capture-pane -t mg-NN -p -e     # the same with colour escape codes
tmux kill-session -t mg-NN
```

- Always pass `--no-audio`. Do not play sound on the user's machine; listening
  checks belong to the human.
- To check what would have been played, add `--record-output <file.wav>` and
  inspect the file after quitting.
- If the screen shows `exit=` the program ended; a non-zero code is a failure
  to investigate.
- Try at least one real recording from the assets folder as well as a
  generated file.
- Put what you observed (a trimmed screen capture is ideal) under "Decisions"
  in your step file and in the pull request. If the screen is wrong, that is a
  failed step even when all tests pass.

## Environment

- WSL2, Ubuntu 22.04, 16 cores, RTX 3060 (6 GB, optional; CPU is the default).
- Installed: Rust toolchain, `build-essential`, `pkg-config`, `libasound2-dev`,
  `libasound2-plugins`, `tmux`, `gh`. No sudo; if you need another system
  package, ask.
- Remote: `origin` on GitHub, public. `gh` is authenticated.
- Audio output goes through WSLg's PulseAudio server (`PULSE_SERVER` is set).
- Test recordings are at `/home/adam/projects/musicgraph/assets/`. Use that
  absolute path: `assets/` is git-ignored, so it does not exist in worktrees
  or in CI. File names contain spaces. They are plain stereo mixes, not
  multitracks. Read them; do not copy, modify or commit them.
- Caches and models go under `~/.cache/musicgraph/`. Tests use a temporary
  cache directory instead.

## For the human: starting an agent

Step 01 runs first, alone:

```bash
git switch develop && git pull
git switch -c feature/01-workspace-and-core-contracts
claude        # prompt: Implement step 01.
```

After its pull request is merged into `develop`, each parallel agent gets its
own worktree, branched from `develop`:

```bash
git fetch origin
git worktree add ../musicgraph-04 -b feature/04-dsp-basics origin/develop
cd ../musicgraph-04 && claude        # prompt: Implement step 04.
```

A bug fix works the same way with `-b bugfix/<slug>` and the prompt
`Fix: <description>`.

When an agent reports done: do the manual checks listed in its pull request,
merge it into `develop` (squash merge keeps one commit per step), and start
the steps it unblocks. `plans/status.sh` shows which those are.

To release: ask an agent to `Prepare release vX.Y.Z`, merge the version pull
request into `develop`, then merge the `Release vX.Y.Z` pull request into
`main` using "Create a merge commit" (never squash, or the two branches
diverge). The tag and the GitHub Release are created automatically.
