#!/usr/bin/env bash
set -euo pipefail

sha=${1:?deployment commit required}
request=${2:?deployment request ID required}
[[ "$sha" =~ ^[a-f0-9]{40}$ && "$request" =~ ^[0-9]+-[0-9]+$ ]]
endpoint=repos/sjh354/infra/actions
title="Deploy blog $sha [$request]"
echo "운영 배포 요청 완료. 대상 SHA: $sha, 요청 ID: $request"

run_id=
for ((attempt = 0; attempt < 24; attempt++)); do
  if ! runs=$(gh api --method GET "$endpoint/workflows/deploy-service.yml/runs" \
      -f branch=main -f event=repository_dispatch -F per_page=100); then
    echo 'infra 배포 실행을 조회하지 못했습니다. 운영 반영 결과를 확인할 수 없습니다.' >&2
    exit 1
  fi
  run_id=$(python3 -c '
import json
import sys

matches = [run["id"] for run in json.load(sys.stdin)["workflow_runs"]
           if run["display_title"] == sys.argv[1]]
if len(matches) > 1:
    sys.exit("같은 요청 ID의 infra 배포 실행이 여러 건입니다.")
if matches:
    print(matches[0])
' "$title" <<< "$runs")
  [[ -z "$run_id" ]] || break
  sleep 5
done
if [[ ! "$run_id" =~ ^[0-9]+$ ]]; then
  echo '요청에 해당하는 infra 배포 실행을 찾지 못했습니다. 재실행 전에 운영 반영 상태를 확인하세요.' >&2
  exit 1
fi

for ((attempt = 0; attempt < 180; attempt++)); do
  if ! result=$(gh api "$endpoint/runs/$run_id" --jq '.status + ":" + (.conclusion // "")'); then
    echo 'infra에서 배포 상태를 조회하지 못했습니다. 운영 반영 결과를 확인할 수 없습니다.' >&2
    exit 1
  fi
  case "$result" in
    completed:success)
      echo "운영 배포 성공. 대상 SHA: $sha"
      exit 0
      ;;
    completed:*)
      echo "infra 배포 실행이 성공하지 않았습니다. 결과: ${result#completed:}, 대상 SHA: $sha" >&2
      exit 1
      ;;
  esac
  sleep 10
done
echo '대기 시간 안에 infra 배포가 끝나지 않았습니다. 재실행 전에 운영 반영 상태를 확인하세요.' >&2
exit 1
