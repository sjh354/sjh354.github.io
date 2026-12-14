"""Signed Local CI의 소스 식별·서명 검증·GHCR 통신. 외부 Python 의존성 없음."""
import base64
import hashlib
import json
import logging
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request

POLICY = '.github/ci-policy.json'
KEYS = '.github/ci-keys.json'
MEDIA = 'application/vnd.oci.image.manifest.v1+json'
ACCEPT = ', '.join([MEDIA, 'application/vnd.docker.distribution.manifest.v2+json',
                    'application/vnd.oci.image.index.v1+json',
                    'application/vnd.docker.distribution.manifest.list.v2+json'])
ARTIFACT = 'application/vnd.sjh354.local-ci.v1+json'
SCHEMA = 'local-ci/v1'
DIGEST = re.compile(r'sha256:[a-f0-9]{64}')


class MissingCIRecord(RuntimeError):
    """GHCR에 요청한 소스의 완료 기록이 없다."""


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True).encode()


def sha(data):
    return 'sha256:' + hashlib.sha256(data).hexdigest()


def command(args, cwd=None, **kwargs):
    result = subprocess.run(args, cwd=cwd, check=False, timeout=kwargs.pop('timeout', 3600), **kwargs)
    if result.returncode:
        raise RuntimeError(f'{Path(args[0]).name} {args[1]} 실패 (종료 코드 {result.returncode})')
    return result


def git(root, *args):
    return command(['git', *args], cwd=root, capture_output=True).stdout


def source_digest(root, commit='HEAD'):
    entries = git(root, 'ls-tree', '-rz', '--full-tree', commit).split(b'\0')
    if any(b' commit ' in entry or entry.startswith(b'120000 ') for entry in entries):
        raise RuntimeError('Local CI는 submodule·심볼릭 링크 소스를 지원하지 않습니다.')
    policy = json.loads(git(root, 'show', f'{commit}:{POLICY}'))
    excluded = tuple(prefix.encode() for prefix in policy.get('source_exclude', []))
    return sha(b'local-ci-source-v1\0' + b'\0'.join(sorted(
        e for e in entries if e and not (excluded and e.split(b'\t', 1)[1].startswith(excluded)))))


def policy_digest(root):
    return sha((Path(root) / POLICY).read_bytes())


def openssl():
    # macOS 기본 LibreSSL 대신 설치된 OpenSSL 3을 선택한다.
    for path in ('/opt/homebrew/opt/openssl@3/bin/openssl', '/usr/local/opt/openssl@3/bin/openssl'):
        if Path(path).is_file():
            return path
    return shutil.which('openssl') or 'openssl'


def verify_envelope(envelope, root, expected):
    keys = json.loads((Path(root) / KEYS).read_text())
    payload = envelope['payload']
    public = keys.get(payload.get('key_id'))
    if not public:
        raise RuntimeError('등록되지 않은 PC의 서명입니다.')
    with tempfile.TemporaryDirectory(prefix='local-ci-verify-') as directory:
        target = Path(directory)
        (target / 'public.pem').write_text(public)
        (target / 'payload').write_bytes(canonical(payload))
        (target / 'signature').write_bytes(base64.b64decode(envelope['signature'], validate=True))
        command([openssl(), 'pkeyutl', '-verify', '-pubin', '-inkey', str(target / 'public.pem'),
                 '-rawin', '-in', str(target / 'payload'), '-sigfile', str(target / 'signature')],
                capture_output=True)
    return verify_payload(payload, root, expected)


def verify_payload(payload, root, expected):
    policy = json.loads((Path(root) / POLICY).read_text())
    if (payload.get('schema') != SCHEMA
            or payload.get('repository') != policy['repository']
            or payload.get('source_digest') != expected
            or payload.get('policy_digest') != policy_digest(root)
            or payload.get('toolchain') != policy['toolchain']):
        raise RuntimeError('완료 기록의 소스·정책·도구 설정이 현재 소스와 다릅니다.')
    if payload.get('checks') != {name: 'passed' for name in policy['checks']}:
        raise RuntimeError('필수 CI 검사가 누락되었거나 실패했습니다.')
    artifacts = payload.get('artifacts', {})
    if set(artifacts) != set(policy['images']):
        raise RuntimeError('운영 이미지가 누락됐습니다.')
    for name, ref in artifacts.items():
        repo, separator, digest = ref.partition('@')
        if separator != '@' or repo != policy['images'][name] or not DIGEST.fullmatch(digest):
            raise RuntimeError('운영 이미지 저장소 또는 digest가 잘못됐습니다.')
    return payload


class RegistryRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, message, headers, new_url):
        if not new_url.startswith('https://'):
            raise RuntimeError('HTTPS가 아닌 registry 리다이렉트입니다.')
        redirected = super().redirect_request(request, fp, code, message, headers, new_url)
        if urllib.parse.urlsplit(new_url).hostname != 'ghcr.io':
            redirected.remove_header('Authorization')
        return redirected


class Registry:
    def __init__(self, repository, push=False):
        self.repository = repository.removeprefix('ghcr.io/')
        self.token = None
        token = os.environ.get('GH_TOKEN')
        if not token:
            token = command(['gh', 'auth', 'token'], capture_output=True).stdout.decode().strip()
        credentials = base64.b64encode(('sjh354:' + token).encode()).decode()
        scope = f'repository:{self.repository}:pull' + (',push' if push else '')
        url = 'https://ghcr.io/token?' + urllib.parse.urlencode({'service': 'ghcr.io', 'scope': scope})
        self.token = json.loads(self.request(url, headers={'Authorization': 'Basic ' + credentials})[0])['token']

    def request(self, path, data=None, method=None, headers=None, *, ci_record=False):
        url = path if path.startswith('https://') else f'https://ghcr.io/v2/{self.repository}/{path}'
        if not url.startswith('https://ghcr.io/'):
            raise RuntimeError('예상하지 못한 registry 업로드 주소입니다.')
        headers = dict(headers or {})
        if self.token:
            headers['Authorization'] = 'Bearer ' + self.token
        logging.debug('GHCR 요청: %s %s', method or 'GET', urllib.parse.urlsplit(url).path)
        req = urllib.request.Request(url, data=data, method=method, headers=headers)
        try:
            with urllib.request.build_opener(RegistryRedirect()).open(req, timeout=120) as response:
                body = response.read(2 * 1024 * 1024 + 1)
                if len(body) > 2 * 1024 * 1024:
                    raise RuntimeError('CI 기록의 크기 제한을 초과했습니다.')
                logging.debug('GHCR 응답: HTTP %s', response.status)
                return body, response.headers
        except urllib.error.HTTPError as error:
            with error:
                if ci_record and error.code == 404:
                    try:
                        codes = {item['code'] for item in json.loads(error.read(8192))['errors']}
                    except (ValueError, KeyError, TypeError):
                        logging.debug('GHCR 404 응답에서 OCI 오류 코드를 확인할 수 없습니다.')
                    else:
                        if codes == {'MANIFEST_UNKNOWN'}:
                            raise MissingCIRecord('GHCR에 이 소스의 로컬 CI 완료 기록이 없습니다.') from None
            raise RuntimeError(f'GHCR {method or "GET"} 실패 (HTTP {error.code}). 로컬 CI 게시·패키지 권한을 확인하세요.') from None

    def blob(self, data):
        digest = sha(data)
        _, headers = self.request('blobs/uploads/', b'', 'POST')
        location = urllib.parse.urljoin('https://ghcr.io', headers['Location'])
        location += ('&' if '?' in location else '?') + urllib.parse.urlencode({'digest': digest})
        self.request(location, data, 'PUT', {'Content-Type': 'application/octet-stream'})
        return {'mediaType': 'application/json', 'digest': digest, 'size': len(data)}

    def publish(self, envelope):
        source = 'https://github.com/' + envelope['payload']['repository']
        config = self.blob(canonical({'architecture': 'amd64', 'os': 'linux', 'config': {'Labels': {
            'org.opencontainers.image.source': source}},
            'rootfs': {'type': 'layers', 'diff_ids': []}}))
        config['mediaType'] = 'application/vnd.oci.image.config.v1+json'
        layer = self.blob(canonical(envelope))
        layer['mediaType'] = ARTIFACT
        manifest = canonical({'schemaVersion': 2, 'mediaType': MEDIA, 'artifactType': ARTIFACT,
                              'config': config, 'layers': [layer], 'annotations': {
                                  'org.opencontainers.image.source': source}})
        tag = 'ci-source-' + envelope['payload']['source_digest'].split(':')[1]
        self.request('manifests/' + tag, manifest, 'PUT', {'Content-Type': MEDIA})
        return 'ghcr.io/' + self.repository + '@' + sha(manifest)

    def envelope(self, digest):
        body, headers = self.request('manifests/ci-source-' + digest.split(':')[1],
                                     headers={'Accept': ACCEPT}, ci_record=True)
        if sha(body) != headers.get('Docker-Content-Digest'):
            raise RuntimeError('OCI manifest digest가 일치하지 않습니다.')
        manifest = json.loads(body)
        if manifest.get('artifactType') != ARTIFACT or len(manifest.get('layers', [])) != 1:
            raise RuntimeError('지원하지 않는 CI OCI 기록입니다.')
        layer = manifest['layers'][0]
        if not DIGEST.fullmatch(layer['digest']):
            raise RuntimeError('잘못된 OCI blob digest입니다.')
        data, _ = self.request('blobs/' + layer['digest'])
        if sha(data) != layer['digest'] or len(data) != layer['size']:
            raise RuntimeError('OCI blob digest가 일치하지 않습니다.')
        return json.loads(data)

    def promote(self, ref, tag):
        if not re.fullmatch(r'[a-f0-9]{40}', tag):
            raise RuntimeError('잘못된 배포 SHA입니다.')
        digest = ref.split('@')[1]
        body, headers = self.request('manifests/' + digest, headers={'Accept': ACCEPT})
        if sha(body) != digest:
            raise RuntimeError('운영 이미지 manifest digest가 일치하지 않습니다.')
        self.request('manifests/' + tag, body, 'PUT', {'Content-Type': headers['Content-Type']})
