#!/usr/bin/env python3
"""격리된 커밋 스냅샷을 검사하고 서명된 결과와 운영 이미지를 게시한다."""
import argparse
import base64
from contextlib import contextmanager
from datetime import datetime, timezone
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tarfile
import tempfile
from ci_common import (KEYS, POLICY, SCHEMA, Registry, canonical, command, git, openssl, policy_digest, sha,
                       source_digest, verify_envelope, verify_payload)

ROOT = Path(__file__).resolve().parents[1]
KEY_DIR = Path.home() / '.config/blog/local-ci'
PROJECT = 'blog-ci'
RUST_CHECKS = ' && '.join([
    'cargo fmt --all --check',
    'cargo clippy --all-targets --locked -- -D warnings',
    'cargo test --locked',
    'cargo build --locked',
])
PAGES = {
    '/health': 200,
    '/': 200,
    '/cv': 200,
    '/assets/math.js': 200,
    '/assets/editor.js': 200,
    '/static/site.css': 200,
    '/admin': 404,
    '/login': 404,
    '/books/missing/': 404,
}


def docker(*args, **kwargs):
    return command(['docker', *map(str, args)], **kwargs)


def compose(source, env, *args, **kwargs):
    return docker('compose', '-p', PROJECT, '--profile', 'dev', '-f', source / 'compose.yaml',
                  '-f', source / 'scripts/ci/compose.yml', *args, env=env, **kwargs)


def init_key(_):
    KEY_DIR.mkdir(parents=True, exist_ok=True, mode=0o700)
    key = KEY_DIR / 'key.pem'
    if not key.exists():
        command([openssl(), 'genpkey', '-algorithm', 'ED25519', '-out', str(key)], capture_output=True)
        key.chmod(0o600)
        command([openssl(), 'pkey', '-in', str(key), '-pubout', '-out', str(KEY_DIR / 'public.pem')], capture_output=True)
    public = (KEY_DIR / 'public.pem').read_text()
    key_id = sha(public.encode()).split(':')[1][:16]
    path = ROOT / KEYS
    keys = json.loads(path.read_text()) if path.exists() else {}
    keys[key_id] = public
    path.write_text(json.dumps(keys, indent=2) + '\n')
    print(f'PC 공개 키 등록: {key_id}. 개인 키는 로컬에만 보관합니다.')


def verify_snapshot(root, commit, destination):
    for entry in git(root, 'ls-tree', '-rz', '--full-tree', commit).split(b'\0'):
        if not entry:
            continue
        metadata, name = entry.split(b'\t', 1)
        mode, kind, oid = metadata.split()
        path = destination / os.fsdecode(name)
        if kind != b'blob' or path.is_symlink() or not path.is_file():
            raise RuntimeError('스냅샷 파일이 커밋과 다릅니다: ' + os.fsdecode(name))
        data = path.read_bytes()
        algorithm = hashlib.sha1 if len(oid) == 40 else hashlib.sha256
        actual = algorithm(f'blob {len(data)}\0'.encode() + data).hexdigest().encode()
        if actual != oid or bool(path.stat().st_mode & 0o111) != (mode == b'100755'):
            raise RuntimeError('검사 중 소스가 변경됐습니다: ' + os.fsdecode(name))


def snapshot(root, commit, destination):
    data = git(root, 'archive', '--format=tar', commit)
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive:
            relative = Path(member.name)
            if relative.is_absolute() or '..' in relative.parts or not (member.isfile() or member.isdir()):
                raise RuntimeError('지원하지 않는 스냅샷 경로입니다.')
            target = destination / relative
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(archive.extractfile(member).read())
                target.chmod(0o755 if member.mode & 0o111 else 0o644)
    verify_snapshot(root, commit, destination)


@contextmanager
def registry_login():
    token = os.environ.get('GH_TOKEN') or command(['gh', 'auth', 'token'], capture_output=True).stdout.decode().strip()
    host = os.environ.get('DOCKER_HOST') or docker('context', 'inspect', '--format', '{{.Endpoints.docker.Host}}', capture_output=True).stdout.decode().strip()
    previous = {name: os.environ.get(name) for name in ('DOCKER_CONFIG', 'DOCKER_HOST')}
    with tempfile.TemporaryDirectory(prefix='blog-ci-auth-') as directory:
        os.environ.update(DOCKER_CONFIG=directory, DOCKER_HOST=host)
        try:
            docker('login', 'ghcr.io', '-u', os.environ.get('GITHUB_ACTOR', 'sjh354'), '--password-stdin',
                   input=token.encode(), capture_output=True)
            yield
        finally:
            for name, value in previous.items():
                if value is None:
                    os.environ.pop(name, None)
                else:
                    os.environ[name] = value


def publish_images(result, policy):
    for name, local in list(result['artifacts'].items()):
        actual = docker('image', 'inspect', local, '--format', '{{.Id}}', capture_output=True).stdout.decode().strip()
        if actual != result['local_image_ids'][name]:
            raise RuntimeError('검사 후 이미지가 바뀌었습니다.')
        docker('push', local)
        digests = json.loads(docker('image', 'inspect', local, '--format', '{{json .RepoDigests}}', capture_output=True).stdout)
        result['artifacts'][name] = next(ref for ref in digests if ref.startswith(policy['images'][name] + '@'))


def publish(result, source, policy, directory):
    key = KEY_DIR / 'key.pem'
    public = (KEY_DIR / 'public.pem').read_text()
    result['key_id'] = sha(public.encode()).split(':')[1][:16]
    if result['key_id'] not in json.loads((source / KEYS).read_text()):
        raise RuntimeError('이 PC의 공개 키가 검사한 커밋에 없습니다.')
    publish_images(result, policy)
    (directory / 'payload.json').write_bytes(canonical(result))
    command([openssl(), 'pkeyutl', '-sign', '-inkey', str(key), '-rawin', '-in', str(directory / 'payload.json'),
             '-out', str(directory / 'signature')], capture_output=True)
    envelope = {'payload': result, 'signature': base64.b64encode((directory / 'signature').read_bytes()).decode()}
    verify_envelope(envelope, source, result['source_digest'])
    (directory / 'statement.json').write_bytes(canonical(envelope))
    print('완료 기록 게시: ' + Registry(policy['attestations'], push=True).publish(envelope))


def check_image(source, env):
    compose(source, env, 'exec', '-T', 'db', 'createdb', '-U', 'blog', 'blog_image')
    compose(source, env, 'run', '--build', '--rm', 'app', 'migrate')
    compose(source, env, 'up', '-d', '--wait', 'app')
    for path, expected in PAGES.items():
        status = compose(source, env, 'exec', '-T', 'app', 'curl', '-s', '-o', '/dev/null', '-w', '%{http_code}',
                         'http://127.0.0.1:80' + path, capture_output=True).stdout
        if status != str(expected).encode():
            raise RuntimeError(f'운영 이미지 응답이 다릅니다: {path} {status.decode()} (기대 {expected})')


def run(args):
    docker('compose', 'version', capture_output=True)
    if git(ROOT, 'status', '--porcelain').strip():
        raise RuntimeError('먼저 변경 사항을 커밋하세요.')
    commit = git(ROOT, 'rev-parse', 'HEAD').decode().strip()
    digest = source_digest(ROOT, commit)
    policy = json.loads((ROOT / POLICY).read_text())
    if args.phase == 'build' and args.tested_source != digest:
        raise RuntimeError('Build 대상 소스가 Test를 통과한 소스와 다릅니다.')
    if args.publish and args.phase != 'all':
        raise RuntimeError('로컬 CI 게시에는 전체 검사와 빌드가 필요합니다.')
    image_tag = 'source-' + digest.split(':')[1]
    if args.github_result:
        if (args.phase != 'build' or os.environ.get('GITHUB_ACTIONS') != 'true'
                or os.environ.get('GITHUB_EVENT_NAME') != 'push'
                or os.environ.get('GITHUB_REF') != 'refs/heads/main'
                or os.environ.get('GITHUB_SHA') != commit
                or os.environ.get('GITHUB_REPOSITORY') != policy['repository']):
            raise RuntimeError('GitHub CI 기록은 이 저장소의 main push 검사에서만 게시합니다.')
        image_tag = 'github-' + os.environ['GITHUB_RUN_ID'] + '-' + os.environ['GITHUB_RUN_ATTEMPT']
    if args.publish and not (KEY_DIR / 'key.pem').exists():
        raise RuntimeError('먼저 ./scripts/ci.sh init-key를 실행하세요.')
    directory = ROOT / 'build/local-ci' / digest.split(':')[1]
    directory.mkdir(parents=True, exist_ok=True)
    image = policy['images']['app'] + ':' + image_tag
    with (ROOT / 'build/local-ci/run.lock').open('w') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError('다른 로컬 CI가 실행 중입니다.') from None
        result = {'schema': SCHEMA, 'repository': policy['repository'], 'commit_sha': commit,
                  'source_digest': digest, 'policy_digest': policy_digest(ROOT), 'toolchain': policy['toolchain'],
                  'created_at': datetime.now(timezone.utc).isoformat(), 'runner': socket.gethostname(),
                  'checks': {}, 'artifacts': {}}
        env = dict(os.environ, CI_POSTGRES_IMAGE=policy['toolchain']['postgres_image'],
                   CI_PLATFORM=policy['toolchain']['platform'], CI_IMAGE=image, CI_SOURCE_DIGEST=digest,
                   CI_USER=f'{os.getuid()}:{os.getgid()}',
                   CI_CARGO_HOME='/usr/local/cargo' if os.getuid() == 1000 else '/tmp/cargo-home')
        with tempfile.TemporaryDirectory(prefix='source-', dir=directory) as temporary:
            source = Path(temporary)
            snapshot(ROOT, commit, source)
            try:
                compose(source, env, 'up', '-d', '--wait', 'db')
                if args.phase != 'build':
                    compose(source, env, 'exec', '-T', 'db', 'createdb', '-U', 'blog', 'blog_test')
                    compose(source, env, 'run', '--rm', 'rust', 'bash', '-ec', RUST_CHECKS)
                if args.phase != 'test':
                    check_image(source, env)
                    result['artifacts']['app'] = image
            finally:
                compose(source, env, 'down', '--remove-orphans', capture_output=True)
            verify_snapshot(ROOT, commit, source)
            if args.phase == 'test':
                if output := os.environ.get('GITHUB_OUTPUT'):
                    with open(output, 'a') as handle:
                        handle.write(f'tested_source={digest}\n')
                print(f'Test 통과: {digest}')
                return
            result['checks'] = {'tests': 'passed', 'image': 'passed'}
            result['local_image_ids'] = {name: docker('image', 'inspect', ref, '--format', '{{.Id}}', capture_output=True).stdout.decode().strip()
                                         for name, ref in result['artifacts'].items()}
            if args.phase == 'all':
                (directory / 'result.json').write_bytes(canonical(result))
            if args.publish:
                with registry_login():
                    publish(result, source, policy, directory)
            if args.github_result:
                with registry_login():
                    publish_images(result, policy)
                verify_payload(result, source, digest)
                args.github_result.write_bytes(canonical(result))
    print(f'로컬 CI 완료: {directory}')


def publish_existing(_):
    if git(ROOT, 'status', '--porcelain').strip():
        raise RuntimeError('먼저 변경 사항을 커밋하세요.')
    digest = source_digest(ROOT)
    directory = ROOT / 'build/local-ci' / digest.split(':')[1]
    result = json.loads((directory / 'result.json').read_text())
    policy = json.loads((ROOT / POLICY).read_text())
    if result['source_digest'] != digest or result['policy_digest'] != policy_digest(ROOT) or result['checks'] != {n: 'passed' for n in policy['checks']}:
        raise RuntimeError('현재 소스의 전체 검사 결과가 없습니다.')
    with registry_login():
        publish(result, ROOT, policy, directory)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='action', required=True)
    sub.add_parser('init-key')
    sub.add_parser('publish')
    run_parser = sub.add_parser('run')
    run_parser.add_argument('--phase', choices=('all', 'test', 'build'), default='all')
    run_parser.add_argument('--tested-source', help='GitHub Test 작업이 통과한 소스 digest')
    publication = run_parser.add_mutually_exclusive_group()
    publication.add_argument('--publish', action='store_true')
    publication.add_argument('--github-result', type=Path, help='main GitHub CI의 이미지 게시와 기록 저장')
    args = parser.parse_args()
    {'init-key': init_key, 'publish': publish_existing, 'run': run}[args.action](args)


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError, ValueError, KeyError, OSError, subprocess.TimeoutExpired) as error:
        print(f'ERROR: {error}', file=sys.stderr)
        sys.exit(1)
