#!/usr/bin/env bash
# Branch protection for this repository, kept as code.
#
#   scripts/repository-settings.sh show     print the rulesets defined here
#   scripts/repository-settings.sh apply    create or update them on GitHub
#
# Only the owner decides when to apply. Administrators may bypass the rules
# when merging a pull request, never by pushing, and can always edit the rules.
set -euo pipefail

# 5 is the built-in repository administrator role; 15368 is GitHub Actions, so
# no other app can report a check named 'gate'.
rulesets="$(jq -n '
  def ruleset($name; $branch; $strict; $methods; $extra): {
    name: $name, target: "branch", enforcement: "active",
    conditions: { ref_name: { include: ["refs/heads/" + $branch], exclude: [] } },
    bypass_actors: [{ actor_type: "RepositoryRole", actor_id: 5, bypass_mode: "pull_request" }],
    rules: ([
      { type: "non_fast_forward" },
      { type: "pull_request", parameters: {
          required_approving_review_count: 0, dismiss_stale_reviews_on_push: false,
          require_code_owner_review: false, require_last_push_approval: false,
          required_review_thread_resolution: false, allowed_merge_methods: $methods } },
      { type: "required_status_checks", parameters: {
          strict_required_status_checks_policy: $strict, do_not_enforce_on_create: true,
          required_status_checks: [{ context: "gate", integration_id: 15368 }] } }
    ] + $extra)
  };
  [ ruleset("develop"; "develop"; true; ["squash", "merge"]; [{ type: "deletion" }]),
    ruleset("main"; "main"; true; ["merge"]; [{ type: "deletion" }]),
    ruleset("release branches"; "release/*"; false; ["squash"]; []) ]')"

case "${1:-}" in
  show) jq . <<<"$rulesets" ;;
  apply)
    repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner)"
    existing="$(gh api "repos/$repo/rulesets")"
    while read -r ruleset; do
      name="$(jq -r .name <<<"$ruleset")"
      id="$(jq -r --arg name "$name" 'map(select(.name == $name))[0].id // empty' <<<"$existing")"
      if [[ -n $id ]]; then
        gh api --method PUT "repos/$repo/rulesets/$id" --input - <<<"$ruleset" >/dev/null
      else
        gh api --method POST "repos/$repo/rulesets" --input - <<<"$ruleset" >/dev/null
      fi
      echo "Applied ruleset '$name'."
    done < <(jq -c '.[]' <<<"$rulesets")
    gh api --method PATCH "repos/$repo" -F delete_branch_on_merge=true >/dev/null
    echo "Merged branches are now deleted automatically." ;;
  *)
    echo "usage: $0 show | apply" >&2
    exit 2 ;;
esac
