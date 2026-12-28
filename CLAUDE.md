# musicgraph — instructions for implementation agents

musicgraph is a terminal "microscope for songs", written entirely in Rust. It is
built step by step from the plans in `plans/`.

## Branches and environments

| Branch | Role | What goes in | Who merges |
|---|---|---|---|
| `main` | production | only tested, verified increments, arriving as a pull request from `develop`; every merge is a release | the human, only |
| `develop` | staging | pull requests from `feature/*` and `bugfix/*` branches | you, once the merge gate passes |
| `feature/NN-slug` | one plan step | your work on step NN, branched from `develop` | — |
| `bugfix/slug` | one bug fix | a fix with a regression test, branched from `develop` | — |

```text
feature/NN-slug ─┐
                 ├─ pull request ─► develop ─ pull request ("Release vX.Y.Z") ─► main ─► tag + GitHub Release
bugfix/slug ─────┘
```

- Always branch from an up-to-date `develop`. A step counts as done for other
  steps once it is merged into `develop`.
- You merge your own pull request into `develop`, without waiting for the
  human, when the merge gate below passes. You never push directly to
  `develop` or `main`.
- Nothing reaches `main` except a pull request from `develop`, and only the
  human merges it. The human is notified at milestones, not for each step.

## What you may be asked to do

| Request | What to do |
|---|---|
| "Implement step NN" | follow "Implementing a step" |
| "Fix: …" or a bug report | follow "Fixing a bug" |
| "Prepare release vX.Y.Z" | follow "Preparing a release" |
| "Review pull request N" | follow "Independent review" |
| what is done, what was last, what is next | follow "Progress questions" |

If you are asked to implement something that is neither a plan step nor a bug
fix, ask which step it belongs to. Do not pick a step yourself and do not work
on more than one.

## Progress questions

Do not implement anything. Run `plans/status.sh` and answer from its output:

- It lists every step with its status, what each unfinished step is waiting
  on, which steps are ready to start now, progress per milestone, open pull
  requests, the latest commits on `develop`, how far `develop` is ahead of
  `main`, and the latest release.
- For "what was implemented last", also read the "Decisions" section of the
  most recently finished step file; it records what was chosen and why.
- The step files are the single source of truth. Do not keep a separate
  progress list anywhere.

## Implementing a step

1. Read `plans/PLAN.md` in full. It is the shared contract: product, crate
   layout, data types, the rules in section 7, the testing layers in section
   12 and the branch, merge and release model in section 13.
2. Read your step file, `plans/steps/NN-*.md`. Do only what it describes.
3. Check that every step under "Depends on" has `Status: done` in its own file
   on `develop`. If one does not, stop and tell the user.
4. Check you are on a branch named `feature/NN-slug` that was created from
   `develop`. If you are on `develop` or `main`, stop and tell the user.
5. Set `Status:` in your step file to `in progress`.
6. Implement the tasks. Edit only the paths listed under "Owns".
7. Verify, in this order:
   - every item under "Acceptance" passes;
   - the extra tests your step owes in the table in PLAN.md section 12 are
     written and pass (property tests, random-key harness tests);
   - `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
     and `cargo test --workspace` are clean;
   - everything under "End-to-end" in your step file is done: the harness
     tests are written and pass, and you ran the real program in tmux and
     looked at the screen (see below);
   - if your step has a real-recordings entry in that table,
     `scripts/test-real.sh` passes.
8. Fill in "Decisions" in your step file, set `Status: done`, and commit.
9. Push your branch and open a pull request into `develop`:
   ```bash
   git push -u origin feature/NN-slug
   gh pr create --base develop --label enhancement \
     --title "Step NN: <step title>" --body "<see below>"
   gh pr checks --watch
   ```
   If a check fails, read `gh run view <id> --log-failed`, fix, and push again.
10. Pass the merge gate (next section) and merge.
11. Run `plans/status.sh`. If your merge completed a milestone and no release
    pull request is open for it, follow "Preparing a release".
12. Report to the user briefly: what was merged, the pull request link, and
    anything you could not verify. The user does not need to act unless you
    had to stop.

Pull request body: what the step delivers; the acceptance items and their
result; what you observed in tmux; contract changes, if any; and a section
headed "For the milestone review" listing every check that needs a person
(copy the items marked that way in the step file, and add any you found). The
title becomes a line in the release notes, so write it for a reader who has
not seen the plan.

## The merge gate into `develop`

Merge only with `scripts/merge-pr.sh <number>`, and only when all of these
hold:

1. Step 7 above is complete.
2. The `gate` check is green on the latest commit.
3. Your branch contains the current tip of `develop`:
   `git fetch origin && git merge origin/develop`, then push. Never rebase,
   never force-push. If that brought in changes, wait for green checks again.
4. An independent review passed after your latest commit (see below).
5. Nothing under "When you must stop" applies.

After the merge, wait for the CI run on `develop`
(`gh run list --branch develop --limit 1`, then `gh run watch <id> --exit-status`).
If it is red, fixing it is your job, immediately, through a `bugfix/*` branch
and the same gate. Do not leave `develop` red, and do not merge onto a red
`develop`.

## Independent review

Before merging, your pull request must be reviewed by an agent that did not
write it and has not seen your reasoning. Start a fresh subagent (or ask the
user for a separate session) and give it only this: the pull request number,
the step file path, and the instruction "Review pull request N following
CLAUDE.md". Do not tell it what you think of the change.

If you are the reviewer:

1. Read `plans/PLAN.md`, the step file, and the diff (`gh pr diff N`). Check
   out the branch in a separate worktree.
2. Re-run the acceptance items yourself. Do not trust the pull request's
   description of the results.
3. Try to break it: empty and tiny inputs, silence, a very long file, a
   terminal at the minimum size and smaller, keys pressed at the wrong time,
   missing files, a cold and a warm cache. For UI steps, run it in tmux.
4. Check the tests are real: each one asserts something that would fail if
   the code were wrong; none was weakened, deleted or marked `#[ignore]` to
   pass; thresholds match the step file; the coverage and mutation reports
   have no unexplained exclusions.
5. Check the rules: nothing outside "Owns" changed without reason; no audio
   or model files; no Python; contract changes recorded; nothing touches
   `main`.
6. Post one comment on the pull request. Either `Independent review: pass`
   with what you ran, or `Independent review: changes needed` with a numbered
   list of findings, each with how to reproduce it.
7. Do not fix anything yourself and do not merge.

If you are the author: fix every finding, or answer it on the pull request
with evidence. Then ask for the review again; the pass must come after your
latest commit. If you and the reviewer cannot agree, stop and ask the user.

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
   title `Fix: <what was wrong, in plain words>`. Pass the same merge gate,
   merge, and report.

## Preparing a release

A release is a merge of `develop` into `main`. Releases follow the milestones
in `plans/PLAN.md` section 13. Do this when the user asks, or when your own
merge completed a milestone.

1. Check that no pull request titled `Release v…` is already open. If one is,
   another agent is handling it; stop.
2. Run `scripts/verify-milestone.sh <A|B|C|D>` on an up-to-date `develop`. If
   anything fails, do not continue: fix it through `bugfix/*` branches first,
   or stop and tell the user if you cannot.
3. On `feature/release-vX.Y.Z`, raise the workspace version in the root
   `Cargo.toml` (and the lock file). Pull request into `develop` titled
   `Release vX.Y.Z: version`, through the normal merge gate.
4. Open a pull request from `develop` into `main` titled `Release vX.Y.Z`.
   Body, in this order:
   - what this release lets the user do, in two or three sentences;
   - the steps and fixes included;
   - the verification table printed by `verify-milestone.sh`;
   - screen captures from a tmux run on a real recording;
   - "Checklist for you": every "For the milestone review" item from the
     pull requests in this release, de-duplicated, written as things to do
     and what to expect (for example: "Play a file and watch the cursor: it
     should stay on the beat; adjust with `[` and `]` if not").
5. Wait for green checks. Do not merge it. Never merge anything into `main`.
6. Tell the user the release pull request is ready for review, with the link.
   This is the one point where the user is expected to act.
7. If the user reports problems, they come back as bug fixes; the open release
   pull request picks them up from `develop`.

## When you must stop and ask the user

- An acceptance item or a threshold cannot be met.
- A shared contract (PLAN.md section 4) needs a change that is not purely
  additive.
- You and the reviewer cannot agree.
- You need a system package, a credential or a repository setting.
- You are implementing step 01 or step 23: the gate does not exist yet, so
  open the pull request, get checks green, and ask the user to merge.
- Anything that would touch `main`, a tag or a release.

## Rules

- No Python, at build time or run time. No FFmpeg. Rust crates and ONNX Runtime
  only.
- Push only your own `feature/*` or `bugfix/*` branch. Merge only into
  `develop`, only your own pull request, only with `scripts/merge-pr.sh`.
  Never push to `develop` or `main` directly, never force-push, never merge
  into `main`, never create tags or releases by hand, never change branch
  protection (step 23 excepted). If a push or a `gh` command fails for
  authentication reasons, stop and tell the user.
- Stay inside "Owns" when implementing a step. If you need something
  elsewhere, wrap it in your own code.
- Shared types and signatures (PLAN.md section 4) are frozen. A purely
  additive change is allowed: record it under a "Contract changes" heading in
  your step file and in PLAN.md section 4 in the same commit, and call it out
  in the pull request. Anything else: stop and ask.
- Never get a pull request through by weakening a check: no lowered
  thresholds, no deleted assertions, no new `#[ignore]`, no tests that run
  code without asserting anything. If a check is wrong, stop and ask.
- Every bug you find becomes a failing test first, then a fix.
- Do not pin crate versions or GitHub Action versions from memory. Add crates
  with `cargo add` and read current documentation.
- No `unwrap` or `expect` on file, device, network or model paths.
- Never commit audio or model files. The repository is public. Tests that need
  audio generate it with `mg-core::testsignal`. Tests that need the model or a
  real recording are marked `#[ignore]` so CI skips them.
- If you find a problem in another step's code while implementing a step, do
  not fix it there. Note it in that step's file under "Decisions"; it becomes
  a `bugfix/` branch, which you may do next if it blocks you.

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
  checks belong to the human, at the milestone review.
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
  absolute path (it is also what `MUSICGRAPH_ASSETS` should be set to):
  `assets/` is git-ignored, so it does not exist in worktrees or in CI. File
  names contain spaces. They are plain stereo mixes, not multitracks. Read
  them; do not copy, modify or commit them.
- Caches and models go under `~/.cache/musicgraph/`. Tests use a temporary
  cache directory instead.

## For the human

Step 01, then step 23, run first, one after the other. You merge those two
pull requests yourself, because the automatic gate is what step 23 builds:

```bash
git switch develop && git pull
git switch -c feature/01-workspace-and-core-contracts
claude        # prompt: Implement step 01.
```

After that, each parallel agent gets its own worktree, branched from
`develop`, and merges its own work:

```bash
git fetch origin
git worktree add ../musicgraph-04 -b feature/04-dsp-basics origin/develop
cd ../musicgraph-04 && claude        # prompt: Implement step 04.
```

A bug fix works the same way with `-b bugfix/<slug>` and the prompt
`Fix: <description>`.

You are asked to act in two situations only:

- An agent had to stop (the cases are listed above).
- A `Release vX.Y.Z` pull request into `main` is ready. Do its checklist on
  the staging build, send back anything wrong as `Fix: …`, and merge it with
  "Create a merge commit" (never squash, or the two branches diverge). The
  tag and the GitHub Release are created automatically.

`plans/status.sh` shows where things stand at any time.
