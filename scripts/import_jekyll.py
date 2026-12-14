import argparse
import json
import re
import shutil
from datetime import datetime, timezone, timedelta
from pathlib import Path

KST = timezone(timedelta(hours=9))
FIGURE = re.compile(r'\{%\s*include\s+figure\.liquid[^%]*?path="assets/img/([^"]+)"[^%]*%\}')
ROW = re.compile(r'<div class="row[^"]*">\s*((?:<div[^>]*>\s*!\[\]\([^)]+\)\s*</div>\s*)+)</div>')
CAPTION = re.compile(r'(!\[\]\(([^)]+)\))\s*\n\s*<div class="caption">\s*(.*?)\s*</div>', re.S)
PAPER_ROW = re.compile(r'^> <p><span>(.*?)</span><span>(.*?)</span></p>$', re.M)
LINK = re.compile(r'<a href="([^"]+)">(.*?)</a>')
DISPLAY_MATH = re.compile(r'^(\s*)\$\$(.+?)\$\$\s*$', re.M)
INLINE_MATH = re.compile(r'\$\$(.+?)\$\$')
BARE_WWW = re.compile(r"(?<![\w/(\[<`.])www\.[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[a-z]{2,}")
PROJECT_ORDER = ["prompt-archive", "svg_drawer", "markdown_editor", "missile-sim", "minesweeper"]


def front_matter(text):
    head, body = text[3:].split("\n---", 1)
    meta = {}
    for line in head.strip().splitlines():
        if ":" in line and not line.startswith((" ", "#")):
            k, v = line.split(":", 1)
            meta[k.strip()] = v.strip().strip('"')
    return meta, body.lstrip("\n")


def slugify(s):
    return re.sub(r"[\W_]+", "-", s.lower()).strip("-")


def paper_block(m):
    lines = []
    for label, value in PAPER_ROW.findall(m.group(0)):
        value = LINK.sub(r"[\2](\1)", value)
        lines.append(f"> **{label}**: {value}  ")
    lines[-1] = lines[-1].rstrip()
    return "\n".join(lines)


def outside_code(text, fn):
    parts = re.split(r"(^```.*?^```)", text, flags=re.M | re.S)
    return "".join(p if i % 2 else fn(p) for i, p in enumerate(parts))


def normalize(text):
    def prose(t):
        t = FIGURE.sub(r"\n\n![](/media/\1)\n\n", t)
        t = ROW.sub(lambda m: " ".join(re.findall(r"!\[\]\([^)]+\)", m.group(1))), t)
        t = CAPTION.sub(lambda m: f'![]({m.group(2)} "{m.group(3)}")', t)
        t = t.replace("<!-- prettier-ignore -->\n", "").replace(' markdown="1"', "")
        t = re.sub(r"(?:^> <p><span>.*\n)+\{: \.block-headinfo\}", paper_block, t, flags=re.M)
        t = re.sub(r"^[ \t]*<br\s*/?>[ \t]*\n", "", t, flags=re.M)
        t = DISPLAY_MATH.sub(lambda m: f"{m.group(1)}$$\n{m.group(1)}{m.group(2).strip()}\n{m.group(1)}$$", t)
        t = INLINE_MATH.sub(r"$\1$", t)
        t = BARE_WWW.sub(lambda m: f"`{m.group(0)}`", t)
        return t

    text = outside_code(text, prose)
    return re.sub(r"\n{3,}", "\n\n", text).strip("\n") + "\n"


def published_at(value):
    value = value.replace("+0900", "+09:00").replace(" +09:00", "+09:00")
    if len(value) == 10:
        return datetime.fromisoformat(value).replace(tzinfo=KST)
    return datetime.fromisoformat(value.replace(" ", "T", 1))


def q(v):
    if v is None:
        return "NULL"
    return "'" + str(v).replace("'", "''") + "'"


def arr(values):
    return "ARRAY[" + ",".join(q(v) for v in values) + "]::text[]" if values else "'{}'::text[]"


def posts(root):
    out = []
    for p in sorted((root / "_posts").glob("20*.md")):
        meta, body = front_matter(p.read_text(encoding="utf-8"))
        slug = p.stem[11:].rstrip("-")
        tags = [slugify(t) for t in meta.get("tags", "").replace(",", " ").split()]
        out.append({
            "slug": slug,
            "title": meta["title"].removeprefix("[논문리뷰] "),
            "description": meta.get("description", ""),
            "category": meta.get("categories", ""),
            "tags": list(dict.fromkeys(t for t in tags if t)),
            "published_at": published_at(meta["date"]).isoformat(),
            "md": normalize(body),
        })
    return out


def projects(root):
    out = []
    for p in sorted((root / "_projects").glob("*.md")):
        meta, body = front_matter(p.read_text(encoding="utf-8"))
        out.append({
            "slug": p.stem,
            "title": meta["title"],
            "url": meta.get("redirect") or None,
            "description": meta.get("description", ""),
            "sort_order": PROJECT_ORDER.index(p.stem),
        })
    return out


def sql(ps, prs):
    lines = ["BEGIN;"]
    for p in ps:
        lines.append(
            "INSERT INTO posts (slug, title, description, category, tags, body_md, published_at) VALUES ("
            f"{q(p['slug'])}, {q(p['title'])}, {q(p['description'])}, {q(p['category'])}, {arr(p['tags'])}, "
            f"{q(p['md'])}, {q(p['published_at'])}) ON CONFLICT (slug) DO UPDATE SET title = EXCLUDED.title, "
            "description = EXCLUDED.description, category = EXCLUDED.category, tags = EXCLUDED.tags, "
            "body_md = EXCLUDED.body_md, published_at = EXCLUDED.published_at, updated_at = now();"
        )
    for p in prs:
        lines.append(
            "INSERT INTO projects (slug, title, url, description, sort_order) VALUES ("
            f"{q(p['slug'])}, {q(p['title'])}, {q(p['url'])}, {q(p['description'])}, {p['sort_order']}) "
            "ON CONFLICT (slug) DO UPDATE SET title = EXCLUDED.title, url = EXCLUDED.url, "
            "description = EXCLUDED.description, sort_order = EXCLUDED.sort_order, updated_at = now();"
        )
    lines.append("COMMIT;")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("root", type=Path)
    ap.add_argument("--sql", type=Path, required=True)
    ap.add_argument("--media", type=Path, required=True)
    ap.add_argument("--json", type=Path)
    a = ap.parse_args()
    ps, prs = posts(a.root), projects(a.root)
    a.sql.write_text(sql(ps, prs), encoding="utf-8")
    shutil.copytree(a.root / "assets/img/blog", a.media / "blog", dirs_exist_ok=True)
    if a.json:
        a.json.write_text(json.dumps([{"name": p["slug"], "md": p["md"]} for p in ps], ensure_ascii=False), encoding="utf-8")
    print(f"{len(ps)} posts, {len(prs)} projects")


if __name__ == "__main__":
    main()
