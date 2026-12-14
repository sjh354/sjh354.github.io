#!/usr/bin/env python3
"""CI 완료 기록을 검증하고 필요하면 검증된 운영 이미지를 승격한다."""
import argparse
import json
import logging
import os
from pathlib import Path
import sys
from ci_common import (POLICY, MissingCIRecord, Registry, git, source_digest,
                       verify_envelope, verify_payload)


def main():
    logging.basicConfig(level=logging.INFO, format='%(levelname)s: %(message)s')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--commit', default='HEAD')
    parser.add_argument('--promote', help='검증된 이미지를 이 main SHA로 재태깅 (재빌드 없음)')
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parents[1])
    record = parser.add_mutually_exclusive_group()
    record.add_argument('--allow-missing', action='store_true', help='로컬 기록이 없으면 local=false 출력')
    record.add_argument('--github-record', type=Path, help='검증된 main CI 실행에서 내려받은 기록')
    args = parser.parse_args()
    root = args.root
    policy = json.loads((root / POLICY).read_text())
    digest = source_digest(root, args.commit)
    output = os.environ.get('GITHUB_OUTPUT')
    if args.github_record:
        payload = verify_payload(json.loads(args.github_record.read_text()), root, digest)
        if payload['commit_sha'] != git(root, 'rev-parse', args.commit).decode().strip():
            raise RuntimeError('GitHub CI 기록의 커밋이 배포 대상과 다릅니다.')
        print(f'GitHub CI 완료 확인: {digest}')
    else:
        try:
            envelope = Registry(policy['attestations']).envelope(digest)
        except MissingCIRecord:
            if not args.allow_missing:
                raise
            if output:
                with open(output, 'a') as handle:
                    handle.write('local=false\n')
            print('로컬 CI 완료 기록이 없습니다.')
            return
        payload = verify_envelope(envelope, root, digest)
        print(f'로컬 CI 완료 확인: {digest} (PC: {payload["key_id"]})')
    if args.promote:
        for ref in payload['artifacts'].values():
            Registry(ref.split('@')[0], push=True).promote(ref, args.promote)
    if output:
        with open(output, 'a') as handle:
            if not args.github_record:
                handle.write('local=true\n')
            for name, ref in payload['artifacts'].items():
                handle.write(f'{name}={ref}\n')


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError, ValueError, KeyError, OSError) as error:
        print(f'ERROR: {error}', file=sys.stderr)
        sys.exit(1)
