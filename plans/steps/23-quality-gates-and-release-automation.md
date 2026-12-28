# Step 23 — Quality gates and release automation

Status: done
Wave: 0 · Depends on: 01 · Parallel with: nothing (every later step is merged through this gate)
Owns: `.github/` (all workflows and `release.yml`), `scripts/`, `deny.toml` or similar tool configuration at the repository root

## Goal

Build the automated gate that lets agents merge into `develop` without a human,
and the tooling that turns a merge into `main` into a release. Numbered 23
because it was added late; it runs second, straight after step 01.

No gate proves the absence of bugs. This one is built so that a wrong change
has to get past several independent kinds of check, and so that what only a
human can judge (how it sounds, how it looks on the real terminal) is collected
for the milestone review instead of being forgotten.

## Tasks

### Gate on every pull request (extend `.github/workflows/ci.yml`)

1. `snapshots`: the test run fails if a snapshot is new or changed but not
   committed (run the snapshot tool in its checking mode).
2. `coverage`: line coverage with `cargo llvm-cov`, per crate. Fail below
   85 % for the library crates (`mg-core`, `mg-io`, `mg-dsp`, `mg-analysis`,
   `mg-playback`, `mg-project`, `mg-tui`) and below 70 % for `musicgraph`.
   Crates that are still stubs are skipped until they contain real code
   (detect this by a marker the implementing step removes, and document it).
   Publish the per-crate table in the job summary.
3. `mutants`: mutation testing with `cargo-mutants`, limited to the lines the
   pull request changes, in `mg-core`, `mg-dsp`, `mg-analysis`, `mg-io`,
   `mg-playback` and `mg-project`. Any surviving mutant fails the job unless
   it is listed, with a reason, in an exclusions file that the reviewer reads.
   Give the job its own time limit and say in the summary what was tested.
4. `package`: release build, then `scripts/package-release.sh`, so packaging
   is exercised on every pull request. On pushes to `develop`, upload the
   result as a workflow artifact named `musicgraph-staging`; on pull requests
   into `main`, upload it as `musicgraph-release-candidate`, which is the
   build the human checks.
5. `release-check` (pull requests into `main` only): the source is a
   `release/*` branch whose name matches the workspace version; that version
   is higher than on `main`, is not `0.0.0`, and no tag `v<version>` exists.
5a. `no-attribution` (every pull request): fail if any commit message in the
   pull request, or its title or body, carries AI attribution: a
   `Co-Authored-By` trailer naming an AI tool or its no-reply address, a
   "Generated with" footer, or a link to an AI coding tool. Keep the pattern
   list in one script with tests, including a test that an ordinary
   human co-author trailer is allowed.
6. `gate`: a final job that depends on all the others and succeeds only if
   they all did. Branch protection requires this one job, so adding a job
   later does not need a settings change.
7. Keep a pull request's total CI time under 30 minutes; if mutation testing
   threatens that, shard it rather than weaken it.

### Nightly workflow (`.github/workflows/nightly.yml`)

8. On a schedule and on manual dispatch, against `develop`: full mutation
   testing of the library crates, the ignored tests that need no model and no
   recordings, and a dependency audit. Also check that every open release
   branch is fully contained in `develop` (no fix lives only on a release
   branch). On failure, open (or update) a single issue titled
   `Nightly failed` with the summary. The same workflow can be dispatched
   against any ref; `verify-milestone.sh` uses that.

### Scripts

9. `scripts/package-release.sh`: builds
   `musicgraph-v<version>-x86_64-unknown-linux-gnu.tar.gz` (binary, README,
   licence file if present) and a SHA-256 file, reading the version from the
   workspace manifest.
10. `scripts/test-real.sh`: runs every real-recording test
    (`cargo test --workspace --release -- --ignored real_`) with
    `MUSICGRAPH_ASSETS` set. It fails if the directory has no recordings, so
    it can never pass by testing nothing.
11. `scripts/verify-milestone.sh <A|B|C|D>`: the pre-release gate, run on
    `develop` by the agent preparing a release. It runs, in order: the full
    local check, `test-real.sh`, the model tests if the model is cached, and
    the ignored performance tests. For the full mutation run it dispatches
    the nightly workflow in CI against `develop` and waits for it, rather
    than running it on this machine, where it would build whole extra copies
    of the project. It finishes with `scripts/disk.sh`, prints one pass/fail
    table and exits non-zero on any failure.
12. `scripts/merge-pr.sh <number>`: the only way agents merge. It refuses
    unless the pull request is one of the allowed kinds, the `gate` check is
    green on the latest commit, the branch contains the current tip of its
    base, and (except for a merge-back) the pull request carries an
    `Independent review: pass` comment made after the latest commit.
    - `feature/*` or `bugfix/*` into `develop`, or `bugfix/*` into
      `release/*`: squash-merge and delete the branch.
    - `release/*` into `develop` (merging release fixes back): merge commit,
      and the release branch is kept.
    - A base of `main`: refuse outright, whatever the source.
    Afterwards it waits for the CI run on the base branch and reports its
    result. The squash commit message is the pull request title and body
    only, with nothing appended.

### Releases (PLAN.md section 13)

13. `.github/workflows/release.yml`: runs on pushes to `main`. If the tag
    `v<version>` already exists or the version is `0.0.0`, it does nothing.
    Otherwise: full checks, release build, package script, create the tag,
    create the GitHub Release with generated notes, attach the archive and
    checksum. It needs permission to write repository contents and nothing
    more.
14. `.github/release.yml`: group generated notes into "New" (label
    `enhancement`), "Fixes" (label `bug`) and "Other".

### Repository settings

15. With `gh api`, protect the branches and record the exact settings in
    "Decisions":
    - `develop`: changes only through pull requests; the `gate` check
      required; branch must be up to date before merging; no force pushes;
      no deletion.
    - `main`: the same, plus linear-history off (release merges are merge
      commits).
    - `release/*` (a pattern rule): creation allowed; afterwards changes only
      through pull requests with the `gate` check; no force pushes.
    - Turn on "delete head branches on merge".
    Do not enforce these on administrators, so the owner can always recover.
    Apply the settings only after this step's own pull request is merged, or
    the merge would be blocked by a check that does not exist yet; tell the
    user when you are about to apply them.

## Acceptance

- On this step's pull request every job is green, and the job summary shows a
  coverage table and a mutation report.
- Demonstrate each gate failing, on a throwaway branch that is never merged,
  and record the run links in "Decisions":
  - a deliberately wrong constant in `mg-core` with its test deleted is
    caught by `mutants` or `coverage`;
  - an uncommitted snapshot change is caught by `snapshots`;
  - a pull request from a branch named `step/x` is caught by `branch-policy`.
- `scripts/merge-pr.sh` has tests (against a fake `gh`) for each refusal
  reason and for each allowed kind of merge, including that a base of `main`
  is always refused and that a release merge-back uses a merge commit.
- `no-attribution` is shown failing on a throwaway pull request whose commit
  carries an AI co-author trailer, and passing on one with a human co-author.
- No commit, pull request text or comment made in this step carries any AI
  attribution.
- `scripts/test-real.sh` passes with the assets folder and fails with an
  empty directory.
- `scripts/package-release.sh` produces an archive whose checksum verifies.
- `release-check` logic has tests for: unchanged version fails, `0.0.0`
  fails, higher version passes, existing tag fails.
- The release workflow cannot run before a merge to `main`. State that
  plainly in "Decisions"; do not claim it was tested end to end.
- After the settings are applied: a direct push to `develop` is rejected, and
  `gh api` shows `gate` as a required check on both branches.

## End-to-end

There is no interactive program yet. The end-to-end check for this step is the
set of deliberately failing pull requests above: each gate must be seen to
fail for the right reason, not just to pass.

## Notes

- Do not pin tool or action versions from memory; read the current
  documentation for `cargo-llvm-cov`, `cargo-mutants` and the GitHub API.
- The repository is public, so GitHub Actions minutes are not a constraint,
  but agent time is: keep the fast feedback (`checks`) first and separate from
  the slow jobs.
- Like step 01, this step's own pull request is merged by the user, because
  the gate it builds does not exist until it lands.

## Decisions

**Results**

- Green run with every job: https://github.com/xpartla/musicgraph/actions/runs/52278057351. Coverage: `mg-core` 100 % of 217
  shipped lines; every other crate is a stub and skipped. The mutation report
  is empty because this step changes no library code.
- Each gate seen failing, on pull requests closed without merging:

  | Pull request | Failed for this reason | Run |
  |---|---|---|
  | #3 wrong octave constant in `mg-core`, its test deleted | `mutants`: 4 survivors in `midi_to_name` (`coverage` still passed) | https://github.com/xpartla/musicgraph/actions/runs/52278060563 |
  | #4 output changed, snapshot not | `snapshots` (and `checks`, `coverage`, which run the same test) | https://github.com/xpartla/musicgraph/actions/runs/52278058592 |
  | #5 branch `step/x`, with a human co-author | `branch-policy`; `no-attribution` passed | https://github.com/xpartla/musicgraph/actions/runs/52278057234 |
  | #6 tool named as co-author | `no-attribution` | https://github.com/xpartla/musicgraph/actions/runs/52278058744 |

- `test-real.sh` passes with the assets folder and fails with an empty one. The
  archive's checksum verifies, locally and in CI.
- **The release workflow has never run.** It cannot before a merge into `main`.
  Its version check and packaging script are tested; tagging and publishing are
  not. `verify-milestone.sh` has only been run as far as its refusals, because
  it needs the tip of `develop`; the scripts it calls were run one by one.

**For later steps**

- **Stub marker.** Coverage and mutation testing skip a source file while it
  contains the words "Not implemented yet". Remove them when you implement the
  file. A file with both the words and tests fails CI.
- **Coverage counts shipped code only.** Test modules inside `src/` are left out;
  they are always covered and would hide untested code.
- **Names of ignored tests.** `real_*` needs recordings, `needs_model_*` the
  model, `needs_device_*` a sound device. Every ignored test in `mg-separate`
  counts as a model test. All other ignored tests run nightly, so they must need
  nothing special.
- **Mutation exclusions** go in `mutants.toml`, one per line with a reason.
  Attributes in the code are rejected. A mutant that hangs the tests counts as
  noticed. Pull requests test only changed lines, so a pull request that only
  deletes tests is caught by the reviewer or the nightly run, not by `mutants`.
- The nightly run includes `mg-tui`, which the pull request job leaves out (as
  the tasks above say), so survivors there first show up at night.
- Mutation jobs use Ubuntu 24.04: the published `cargo-mutants` does not start on
  22.04. Everything that ships is still built on 22.04.
- CI also runs when a pull request's title, body or target is edited.

**Merge script**

- "After the latest commit" is measured from when CI first saw the commit,
  because commit dates come from the author's machine. Only comments by people
  with access count, and the latest review decides.
- **Merge-backs may be behind `develop`.** A release branch must never take in
  `develop`, so a merge-back could get stuck once `develop` had moved on. The
  owner decided that agents may merge it anyway. Only then does the script use
  the administrator bypass, after checking that the gate is green and there are
  no conflicts. `merge-pr-test.sh` covers this.

**Nightly**

- GitHub runs schedules only from the default branch. The owner made `develop`
  the default, so scheduled runs start now instead of after the first release.
- The first full run left 28 of 317 mutants in `mg-core` alive, all in
  `testsignal.rs`; see the note in step 01. The nightly stays red until a
  `bugfix/` branch deals with them.

**Repository settings**, applied on 2026-12-28 after the merge. A direct push to
`develop` and to a test release branch was rejected; creating the release branch
was allowed. `scripts/repository-settings.sh show` prints the rules and `apply`
sets them:

- Rulesets for `develop`, `main` and `release/*`: pull requests only, the `gate`
  check from GitHub Actions required, no force pushes. `develop` and `main` also
  forbid deletion and require an up-to-date branch. Merge methods: squash or
  merge commit into `develop`, merge commit into `main`, squash into `release/*`.
- Merged branches are deleted automatically. `merge-pr.sh` restores a release
  branch if that removes it after a merge-back.
- Administrators can bypass the rules when merging a pull request but not by
  pushing. A full exemption would let the owner's own account, which agents use,
  push to `develop`. The owner can still edit or switch off the rules.
- From the second release on, the release branch lacks the previous release's
  merge commit, so GitHub will call it out of date. Merge it with the bypass.

**Changes outside "Owns"**: the `scripts` target in `Makefile` runs every script
test, and `main.rs` in `musicgraph` got the stub marker in a comment.

**Fixed later**

- `disk.sh` stopped before the total, with the exit code that means "over
  budget", when a file or folder was deleted while it was being measured.
  `disk-test.sh` covers this and both budgets.
- `test-real.sh` also ran the sound device test, because its filter `real_`
  matches any part of a name, here `..._at_real_time`. It now leaves out
  `needs_model_*` and `needs_device_*`; `test-real-test.sh` covers this.
- A mutation job of the nightly died without naming a mutant. The mutant
  `replace -= with +=` in `NullBackend::advance` makes the playback tests record
  audio without end, at 0.4 GB per second on the runner. The time limit for a
  mutant follows from how long the tests take; when step 02 raised it from 20 to
  about 130 seconds, that was enough to use up the runner's 16 GB. Each test
  program may now use 4 GB (`limit-memory.sh`), after which it aborts and the
  mutant counts as caught. The limit does not cover the compiler, whose failure
  would pass for a mutant that does not compile. `run-mutants-test.sh` covers this.
