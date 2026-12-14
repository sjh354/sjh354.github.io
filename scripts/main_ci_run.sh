#!/usr/bin/env bash
set -euo pipefail

repo=${1:?repository required}
sha=${2:?main commit required}
[[ "$repo" == sjh354/sjh354.github.io && "$sha" =~ ^[a-f0-9]{40}$ ]]

run=$(gh api --method GET "repos/$repo/actions/workflows/ci.yml/runs" \
  -f branch=main -f event=push -f head_sha="$sha" -f status=success \
  --jq '.workflow_runs | map(select(.conclusion == "success" and .event == "push" and .head_branch == "main" and .head_repository.full_name == .repository.full_name)) | .[0] | select(. != null) | .id')
if [[ ! "$run" =~ ^[0-9]+$ ]]; then
  echo "CI has not succeeded on main for $sha." >&2
  exit 1
fi

details=$(gh api "repos/$repo/actions/runs/$run" --jq '[.head_sha, .conclusion] | @tsv')
[[ "$details" == "$sha"$'\t'success ]]
printf '%s\n' "$run"
