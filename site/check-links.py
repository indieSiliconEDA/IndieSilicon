"""Link check for the built site (standard library only).

Usage: python -I site/check-links.py site/book

Checks every relative link, image and anchor in the built HTML. External links (http, https,
mailto) are counted but not fetched: a flaky network must not break the build. Exit status 1
when anything internal is broken.
"""

import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.links = []  # (attribute, value)

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            self.ids.add(a["id"])
        if tag == "a" and "name" in a:
            self.ids.add(a["name"])
        for key in ("href", "src"):
            if a.get(key) and tag in ("a", "img", "link", "script"):
                self.links.append((key, a[key]))


def parse(path):
    page = Page()
    page.feed(path.read_text(encoding="utf-8"))
    return page


def main(root):
    root = Path(root).resolve()
    pages = {p: parse(p) for p in sorted(root.rglob("*.html"))}
    if not pages:
        print(f"no HTML files under {root}")
        return 1
    errors, external = [], 0
    for path, page in pages.items():
        for _, value in page.links:
            parts = urlsplit(value)
            if parts.scheme in ("http", "https", "mailto"):
                external += 1
                continue
            if parts.scheme or value.startswith("//"):
                errors.append(f"{path.relative_to(root)}: unsupported link {value}")
                continue
            target = path if not parts.path else (path.parent / unquote(parts.path)).resolve()
            if target.is_dir():
                target = target / "index.html"
            if not target.is_file() or root not in target.parents and target != root:
                errors.append(f"{path.relative_to(root)}: broken link {value}")
                continue
            if parts.fragment and target.suffix == ".html":
                other = pages.get(target) or parse(target)
                if unquote(parts.fragment) not in other.ids:
                    errors.append(f"{path.relative_to(root)}: missing anchor {value}")
    for e in errors:
        print(e)
    print(f"checked {len(pages)} pages, {external} external links not fetched, {len(errors)} problems")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "site/book"))
