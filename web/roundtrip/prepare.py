import json
import re
import sys
from pathlib import Path

FIGURE = re.compile(r'\{%\s*include\s+figure\.liquid[^%]*?path="([^"]+)"[^%]*%\}')


def body(text):
    if text.startswith("---"):
        end = text.index("\n---", 3)
        text = text[end + 4:]
    text = FIGURE.sub(lambda m: f"![](/media/{m.group(1).removeprefix('assets/img/')})", text)
    return text.strip("\n") + "\n"


def main(posts_dir, out):
    posts = [
        {"name": p.stem, "md": body(p.read_text(encoding="utf-8"))}
        for p in sorted(Path(posts_dir).glob("20*.md"))
    ]
    Path(out).write_text(json.dumps(posts, ensure_ascii=False), encoding="utf-8")
    print(len(posts))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
