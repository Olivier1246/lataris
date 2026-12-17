#!/usr/bin/env bash
# The repository's settings on GitHub are the ones docs/RELEASE.md relies on. Reads only; run it before a release
# with a login that may see the settings (gh auth status).
#
#   scripts/github_settings_check.sh [OWNER/NAME]
set -uo pipefail
repo="${1:-lataris-network/lataris}"
fails=0
# want DESCRIPTION WANTED PATH JQ
want() {
  local got
  got="$(gh api "$3" --jq "$4" 2>&1)" || got="unreadable: $got"
  if [ "$got" = "$2" ]; then echo "ok   $1"; else echo "FAIL $1: ${got:0:160} (wanted $2)" >&2; fails=$((fails + 1)); fi
}
want "the release environment has no administrator bypass" false "repos/$repo/environments/release" '.can_admins_bypass'
want "the release environment asks for a review" true "repos/$repo/environments/release" '[.protection_rules[].type] | index("required_reviewers") != null'
want "the release environment takes v* tags only" 'v*' "repos/$repo/environments/release/deployment-branch-policies" '[.branch_policies[].name] | join(" ")'
want "workflows run only actions pinned to a commit" true "repos/$repo/actions/permissions" '.sha_pinning_required'
want "a workflow's token may only read by default" read "repos/$repo/actions/permissions/workflow" '.default_workflow_permissions'
want "main cannot be deleted or rewritten" true "repos/$repo/rules/branches/main" '[.[].type] | (index("deletion") != null and index("non_fast_forward") != null)'
ids="$(gh api "repos/$repo/rulesets" --jq '.[] | select(.target == "tag" and .enforcement == "active") | .id' 2>/dev/null)"
tags=missing
for id in $ids; do
  [ "$(gh api "repos/$repo/rulesets/$id" --jq '(.conditions.ref_name.include | index("refs/tags/v*") != null) and ([.rules[].type] | (index("deletion") != null and index("update") != null)) and (.bypass_actors | length == 0)')" != true ] || tags=present
done
if [ "$tags" = present ]; then echo "ok   v* tags can never be moved or deleted"; else echo "FAIL no active rule keeps v* tags where they are" >&2; fails=$((fails + 1)); fi
want "secrets are refused at the push" enabled "repos/$repo" '.security_and_analysis.secret_scanning_push_protection.status'
want "the organisation requires two-factor login" true "orgs/${repo%%/*}" '.two_factor_requirement_enabled'
[ "$fails" = 0 ] || { echo "$fails setting(s) differ" >&2; exit 1; }
echo "the settings are as docs/RELEASE.md says"
