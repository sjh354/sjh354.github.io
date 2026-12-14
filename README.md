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

## 기존 Jekyll 글 이전

`scripts/import_jekyll.py`가 `_posts/`, `_projects/`를 읽어 SQL을 만들고 `assets/img/blog/`를 `media/blog/`로 복사합니다. 같은 slug가 있으면 덮어씁니다.

```bash
python3 scripts/import_jekyll.py . --sql /tmp/import.sql --media media
docker exec -i blog-dev-db-1 psql -v ON_ERROR_STOP=1 -U blog < /tmp/import.sql
```

운영 DB 이전을 마칠 때까지 `_posts/`, `_projects/`, `assets/img/blog/`는 지우지 않습니다.

## 문서만 변경한 경우의 CI

문서 전용 변경은 `.github/ci-docs.json`에 지정한 안내 파일과 문서 디렉터리의
`.md`, `.txt`, `.rst`, `.adoc` 파일만 바뀐 경우입니다. `scripts/ci_changes.py`가
변경 범위를 먼저 확인하며, 문서만 바뀌면 로컬 CI·이미지 게시·자동 배포를 생략합니다.
GitHub에서는 가벼운 변경 분류만 실행합니다. 코드와 섞인 변경, 실행 권한·심볼릭 링크 변경,
기준 커밋을 확인할 수 없는 변경은 전체 CI를 실행합니다. 정책 게시 원고·블로그 글·
`requirements.txt`·`robots.txt` 등 실행·게시 입력은 문서 제외 목록에 넣지 않습니다.
수동 workflow 실행과 정기 보안 검사는 그대로 실행합니다.
