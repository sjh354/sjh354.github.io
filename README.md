# Homepage

sjh354.xyz를 서빙하는 Rust(axum) 서버입니다. 글과 프로젝트는 PostgreSQL에 저장하고, 요청마다 DB를 조회해 HTML을 렌더링합니다.

- 메인·CV 페이지: `templates/`의 askama 템플릿
- 글 본문: DB의 마크다운을 comrak으로 렌더링, 수식은 KaTeX(`web/src/math.js`)로 브라우저에서 렌더링
- 이미지: `MEDIA_DIR` 폴더를 `/media`로 제공
- 책: `BOOKS_DIR/<저장소 이름>/` 폴더를 `/books/<저장소 이름>/`으로 제공

## 로컬 실행

```bash
cp .env.example .env
docker compose -p blog-dev up -d db
npm --prefix web ci
npm --prefix web run build
set -a && . ./.env && set +a
cargo run -- migrate
cargo run -- serve
```

`docker compose`는 처음 볼륨을 만들 때 `scripts/dev-db/`의 SQL로 테스트용 `blog_test` DB도 만듭니다.

## 테스트

```bash
TEST_DATABASE_URL=postgres://blog:blog@127.0.0.1:55432/blog_test cargo test
```

테스트는 `TEST_DATABASE_URL` DB의 `posts`, `projects`, `sessions`, `books` 테이블을 비우므로 개발 DB와 다른 DB를 지정합니다.

## 관리 화면

공개 페이지에는 관리 화면으로 가는 링크가 없습니다. `/login`에 직접 접속해야 로그인할 수 있습니다.

- Cloudflare Access에서 `sjh354.xyz/login` 경로만 보호하는 Self-hosted 애플리케이션을 만들고, 허용 이메일 정책을 붙입니다.
- 서버는 `Cf-Access-Jwt-Assertion` 헤더의 JWT를 팀 공개 키로 검증하고, audience·발급자·만료·`ADMIN_EMAILS`를 확인한 뒤 14일짜리 세션 쿠키를 발급합니다.
- 로그인하지 않은 상태에서 `/login`과 `/admin`은 404로 응답합니다.
- 설정값: `CF_ACCESS_TEAM_DOMAIN`, `CF_ACCESS_AUD`, `ADMIN_EMAILS` (`.env.example` 참고)
- 로컬에서는 디버그 빌드에서만 `DEV_LOGIN_EMAIL`로 검증 없이 로그인할 수 있습니다.

## 책

책은 각 저장소가 빌드한 HTML을 GitHub Release로 올리고, 이 서버가 받아 와서 제공합니다.

- 책 저장소는 빌드 결과 폴더의 내용을 `tar -czf book.tar.gz -C _book .`로 묶어 최신 Release에 `book.tar.gz`로 첨부합니다. 맨 위에 `index.html`이 있어야 합니다.
- 관리 화면의 Books에서 `소유자/저장소`를 입력하면 최신 Release를 내려받아 `/books/<저장소 이름 소문자>/`로 제공하고, 메인 페이지의 4 BOOKS 절에 `index.html`의 `<title>`로 표시합니다.
- 책을 갱신하면 Sync를 누릅니다. 새 파일을 `BOOKS_DIR/.staging`에 모두 푼 뒤 기존 폴더와 바꾸므로, 실패하면 기존 책이 그대로 남습니다.
- 압축 파일은 200MB, 푼 크기는 1GB, 파일 수는 20,000개까지 받습니다. 파일·폴더가 아닌 항목이나 폴더 밖을 가리키는 경로가 있으면 거절합니다.
- 공개 저장소의 Release만 받을 수 있습니다. 서버에서 `api.github.com`과 `github.com`으로 나가는 연결이 필요합니다.

## CI와 배포

다른 개인 서비스(ggultarae·kronota)와 같은 구조입니다. PR과 main push마다 GitHub Actions의 `CI`(`.github/workflows/ci.yml`)가 검사합니다. 이 PC에서 같은 소스의 서명된 검사 기록을 게시해 두었으면 그 결과를 쓰고, 없으면 GitHub runner에서 같은 Docker 검사와 운영 이미지 빌드를 실행합니다. 서버 반영은 `sjh354/infra`가 맡습니다.

```bash
./scripts/ci.sh init-key        # PC마다 최초 1회. 공개 키를 .github/ci-keys.json에 등록하고 커밋합니다
./scripts/ci.sh run --publish   # 선택. 커밋된 HEAD를 이 PC에서 검사하고 이미지·검사 기록을 GHCR에 게시합니다
```

`run`은 HEAD를 `build/local-ci/` 아래에 스냅샷으로 풀고, `docker compose`(프로젝트 `blog-ci`, `scripts/ci/compose.yml` 덧씌움)로 아래를 순서대로 실행합니다. 개발용 DB·포트·볼륨과 겹치지 않습니다.

1. `rust`: `cargo fmt --check`, `clippy -D warnings`, `cargo test`(임시 DB `blog_test`), `cargo build`
2. `app`: 운영 이미지(`ghcr.io/sjh354/blog:source-<소스 digest>`) 빌드 → 빈 DB에 `blog migrate` → 헬스체크 → 공개 페이지·`/assets` 번들이 200, `/admin`·`/login`이 404인지 확인. 운영과 같이 읽기 전용 루트 파일 시스템과 `cap_drop: ALL`로 실행합니다.

`--publish`를 붙이면 이미지를 push하고 검사 결과를 이 PC의 키(`~/.config/blog/local-ci/key.pem`)로 서명해 `ci-source-<digest>` 태그로 게시합니다.

GitHub에서는 같은 `local_ci.py`를 단계별로 실행합니다. `Test` 작업이 1단계(`--phase test`)를, `Build` 작업이 2단계(`--phase build`)를 실행하고, `verify` 작업이 두 결과를 확인합니다. main push에서는 검사한 이미지를 `github-<실행 ID>-<시도>` 태그로 push하고 검사 기록을 실행 산출물 `github-ci`로 남깁니다. 문서만 바뀐 PR은 검사를 건너뜁니다.

운영 배포는 자동으로 하지 않습니다. 저장소 소유자가 main에서 `Deploy`(`.github/workflows/deploy.yml`)를 직접 실행하면, 그 커밋의 main `CI`가 성공했는지 확인하고, 서명된 로컬 기록이나 GitHub CI 기록으로 이미지를 검증해 커밋 SHA 태그를 붙인 뒤, `sjh354/infra`에 `{"service":"blog","sha":…,"request_id":…}` 배포를 요청하고 infra 배포 결과까지 기다립니다. 이 작업은 GitHub 환경 `production`에서 실행됩니다.

운영 이미지는 서버와 `web/dist` 번들(`/usr/share/blog/assets`)을 함께 담고 80번 포트로 제공합니다. 서버는 시작할 때 마이그레이션하지 않고, 배포 때 infra가 DB 소유자 역할로 `blog migrate`를 먼저 실행합니다. 업로드 이미지와 책은 `/data/media`, `/data/books`에 둡니다.

## 문서만 변경한 경우의 CI

문서 전용 변경은 `.github/ci-docs.json`에 지정한 안내 파일과 문서 디렉터리의
`.md`, `.txt`, `.rst`, `.adoc` 파일만 바뀐 경우입니다. `scripts/ci_changes.py`가
변경 범위를 먼저 확인하며, 문서만 바뀌면 로컬 CI·이미지 게시·자동 배포를 생략합니다.
GitHub에서는 가벼운 변경 분류만 실행합니다. 코드와 섞인 변경, 실행 권한·심볼릭 링크 변경,
기준 커밋을 확인할 수 없는 변경은 전체 CI를 실행합니다. 정책 게시 원고·블로그 글·
`requirements.txt`·`robots.txt` 등 실행·게시 입력은 문서 제외 목록에 넣지 않습니다.
수동 workflow 실행과 정기 보안 검사는 그대로 실행합니다.
