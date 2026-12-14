#!/usr/bin/env bash
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
if [[ "${1:-}" == run ]] && [[ "$(python3 "$root/scripts/ci_changes.py")" == false ]]; then
  echo 'INFO: 문서만 변경되어 로컬 CI·이미지 게시를 생략합니다.'
  exit 0
fi
if [[ "${1:-}" == run ]]; then
  python3 "$root/scripts/test_ci_changes.py"
fi
mkdir -p "$root/build/local-ci"
log="$root/build/local-ci/run-$(date -u +%Y%m%dT%H%M%SZ)-$$.log"
python3 -u "$root/scripts/local_ci.py" "$@" 2>&1 | tee "$log"
rm -- "$log" || echo 'WARN: 성공한 로컬 CI 로그를 삭제하지 못했습니다.' >&2
