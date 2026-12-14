# Homepage

sjh354.xyz를 서빙하는 Rust(axum) 서버입니다. 글과 프로젝트는 PostgreSQL에 저장하고, 요청마다 DB를 조회해 HTML을 렌더링합니다.

- 메인·CV 페이지: `templates/`의 askama 템플릿
- 글 본문: DB의 마크다운을 comrak으로 렌더링, 수식은 KaTeX(`web/src/math.js`)로 브라우저에서 렌더링
- 이미지: `MEDIA_DIR` 폴더를 `/media`로 제공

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

테스트는 `TEST_DATABASE_URL` DB의 `posts`, `projects` 테이블을 비우므로 개발 DB와 다른 DB를 지정합니다.

## 관리 화면

공개 페이지에는 관리 화면으로 가는 링크가 없습니다. `/login`에 직접 접속해야 로그인할 수 있습니다.

- Cloudflare Access에서 `sjh354.xyz/login` 경로만 보호하는 Self-hosted 애플리케이션을 만들고, 허용 이메일 정책을 붙입니다.
- 서버는 `Cf-Access-Jwt-Assertion` 헤더의 JWT를 팀 공개 키로 검증하고, audience·발급자·만료·`ADMIN_EMAILS`를 확인한 뒤 14일짜리 세션 쿠키를 발급합니다.
- 로그인하지 않은 상태에서 `/login`과 `/admin`은 404로 응답합니다.
- 설정값: `CF_ACCESS_TEAM_DOMAIN`, `CF_ACCESS_AUD`, `ADMIN_EMAILS` (`.env.example` 참고)
- 로컬에서는 디버그 빌드에서만 `DEV_LOGIN_EMAIL`로 검증 없이 로그인할 수 있습니다.

## 기존 Jekyll 글 이전

Jekyll 파일은 이 브랜치에서 지웠으므로, 이전할 때는 Jekyll 마지막 커밋(`bdfbfe0`)을 따로 꺼내서 읽습니다. `scripts/import_jekyll.py`가 `_posts/`, `_projects/`를 읽어 SQL을 만들고 `assets/img/blog/`를 `media/blog/`로 복사합니다. 글은 같은 slug가 있으면 덮어쓰고, 프로젝트는 `projects` 테이블이 비어 있을 때만 넣습니다.

```bash
git worktree add /tmp/jekyll-src bdfbfe0
python3 scripts/import_jekyll.py /tmp/jekyll-src --sql /tmp/import.sql --media media
docker exec -i blog-dev-db-1 psql -v ON_ERROR_STOP=1 -U blog < /tmp/import.sql
git worktree remove /tmp/jekyll-src
```

## 문서만 변경한 경우의 CI

문서 전용 변경은 `.github/ci-docs.json`에 지정한 안내 파일과 문서 디렉터리의
`.md`, `.txt`, `.rst`, `.adoc` 파일만 바뀐 경우입니다. `scripts/ci_changes.py`가
변경 범위를 먼저 확인하며, 문서만 바뀌면 로컬 CI·이미지 게시·자동 배포를 생략합니다.
GitHub에서는 가벼운 변경 분류만 실행합니다. 코드와 섞인 변경, 실행 권한·심볼릭 링크 변경,
기준 커밋을 확인할 수 없는 변경은 전체 CI를 실행합니다. 정책 게시 원고·블로그 글·
`requirements.txt`·`robots.txt` 등 실행·게시 입력은 문서 제외 목록에 넣지 않습니다.
수동 workflow 실행과 정기 보안 검사는 그대로 실행합니다.
