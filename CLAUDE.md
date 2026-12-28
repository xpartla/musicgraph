# musicgraph — instructions for implementation agents

musicgraph is a terminal "microscope for songs", written entirely in Rust. It is
built step by step from the plans in `plans/`. You are here to implement one
step.

## Which step

The user tells you a step number, for example "Implement step 04". Your step
file is `plans/steps/04-*.md`. If you are asked to implement something and no
step number was given, ask for one. Do not pick a step yourself and do not work
on more than one.

## Progress questions

If the user asks what has been done, what was implemented last, or what comes
next, do not implement anything. Run `plans/status.sh` and answer from its
output:

- It lists every step with its status, what each unfinished step is waiting
  on, which steps are ready to start now, the latest commits on `main`, and
  any unmerged `step/*` branches with their own status.
- For "what was implemented last", also read the "Decisions" section of the
  most recently finished step file; it records what was chosen and why.
- The step files are the single source of truth. Do not keep a separate
  progress list anywhere.

## Procedure

1. Read `plans/PLAN.md` in full. It is the shared contract: product, crate
   layout, data types, the rules in section 7 and the testing layers in
   section 12.
2. Read your step file. Do only what it describes.
3. Check that every step under "Depends on" has `Status: done` in its own file.
   If one does not, stop and tell the user.
4. Check you are on a branch named `step/NN-slug`. If you are on `main`, or the
   repository has no commits or no remote, stop and tell the user.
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
9. Push your branch (`git push -u origin step/NN-slug`) and wait for CI:
   `gh run list --branch step/NN-slug --limit 1`, then
   `gh run watch <id> --exit-status`. If it fails, read
   `gh run view <id> --log-failed`, fix, and push again. You are not done
   until CI is green.
10. Report to the user: what passed, the CI run link, what you saw in tmux,
    what you could not verify, and anything that needs a human to check by ear
    or by eye.

## Rules

- No Python, at build time or run time. No FFmpeg. Rust crates and ONNX Runtime
  only.
- Push only your own `step/NN-slug` branch. Never commit to, merge into or push
  `main`. Never force-push. Do not open, merge or close pull requests unless
  the user asks. If a push or a `gh` command fails for authentication reasons,
  stop and tell the user.
- Stay inside "Owns". If you need something elsewhere, wrap it in your own code.
- Shared types and signatures (PLAN.md section 4) are frozen. If one must
  change, make the smallest additive change, record it under a "Contract
  changes" heading in your step file and in PLAN.md section 4 in the same
  commit, and call it out in your report.
- Do not pin crate versions or GitHub Action versions from memory. Add crates
  with `cargo add` and read current documentation.
- No `unwrap` or `expect` on file, device, network or model paths.
- Never commit audio or model files. Tests that need audio generate it with
  `mg-core::testsignal`. Tests that need the model or a real recording are
  marked `#[ignore]` so CI skips them.
- If an acceptance item cannot be met, do not loosen it silently. Say so in
  "Decisions" and in your report.
- If you find a problem in another step's code, do not fix it. Note it in that
  step's file under "Decisions" and tell the user.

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
  in your step file. If the screen is wrong, that is a failed step even when
  all tests pass.

## Environment

- WSL2, Ubuntu 22.04, 16 cores, RTX 3060 (6 GB, optional; CPU is the default).
- Installed: Rust toolchain, `build-essential`, `pkg-config`, `libasound2-dev`,
  `libasound2-plugins`, `tmux`, `gh`. No sudo; if you need another system
  package, ask.
- Audio output goes through WSLg's PulseAudio server (`PULSE_SERVER` is set).
- Test recordings are at `/home/adam/projects/musicgraph/assets/`. Use that
  absolute path: `assets/` is git-ignored, so it does not exist in worktrees
  or in CI. File names contain spaces. They are plain stereo mixes, not
  multitracks. Read them; do not copy, modify or commit them.
- Caches and models go under `~/.cache/musicgraph/`. Tests use a temporary
  cache directory instead.

## For the human: starting an agent

Before the first agent: the repository exists, has a remote, and has an initial
commit on `main` containing `CLAUDE.md`, `plans/` and `.gitignore`.

Step 01 runs first, alone:

```bash
git switch -c step/01-workspace-and-core-contracts
claude        # prompt: Implement step 01.
```

After it is merged, each parallel agent gets its own worktree:

```bash
git worktree add ../musicgraph-04 -b step/04-dsp-basics
cd ../musicgraph-04 && claude        # prompt: Implement step 04.
```

When an agent reports done, do any manual checks it lists, merge its branch
into `main`, push `main`, and start the steps it unblocks. `plans/status.sh`
shows which those are.
