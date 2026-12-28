#!/usr/bin/env python3
"""The website in site/: every link in it leads to a file or an anchor that exists, the site's whole addresses too, and
the JSON-LD parses. No network. Run: python3 tests/site/check.py"""
import html.parser
import json
import os
import posixpath
import re
import sys
import urllib.parse

SITE = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../site"))
BASE = "https://anycu.github.io/any-computer-use/"
HOST = "https?://" + re.escape(urllib.parse.urlsplit(BASE).netloc)
bad, checked = [], 0


class Page(html.parser.HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids, self.links, self.data, self.in_data, self.hidden = set(), [], [], False, False
        self.feed(text)
        self.close()

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        self.ids.add(a.get("id"))
        self.in_data = tag == "script" and a.get("type") == "application/ld+json"
        if self.in_data:
            self.data.append("")
        # The film's files are missing until its section is shown (site/README.md).
        self.hidden = self.hidden or (tag == "section" and "hidden" in a)
        if not self.hidden:
            self.links += [a[k] for k in ("href", "src", "poster") if a.get(k) is not None]
            self.links += [part.split()[0] for part in (a.get("srcset") or "").split(",") if part.strip()]

    def handle_endtag(self, tag):
        self.in_data = False
        self.hidden = self.hidden and tag != "section"

    def handle_data(self, data):
        if self.in_data:
            self.data[-1] += data


def leads(name, link):
    """Notes a link of the file `name` that leads nowhere. Names are compared exactly: GitHub's are case-sensitive, a Mac's aren't."""
    global checked
    if link.startswith(BASE):
        at, link = "", link[len(BASE):]
    elif re.match(r"[a-z][a-z0-9+.-]*:|//", link, re.I):
        return
    else:
        at = name
    checked += 1
    path, _, anchor = link.partition("#")
    path = urllib.parse.unquote(path.partition("?")[0])
    to = posixpath.normpath(posixpath.join(posixpath.dirname(at), path)) if path else at or "index.html"
    if to not in texts and path.endswith(("/", ".")) or to == ".":
        to = posixpath.normpath(posixpath.join(to, "index.html"))
    if to not in texts:
        bad.append(f"{name}: no such file: {link or BASE}")
    elif anchor and to in pages and urllib.parse.unquote(anchor) not in pages[to].ids:
        bad.append(f"{name}: no such anchor: {link}")


texts = {}
for folder, _, names in os.walk(SITE):
    for n in names:
        if not n.startswith("."):  # (left out of the upload)
            full = os.path.join(folder, n)
            texts[os.path.relpath(full, SITE)] = open(full, encoding="utf-8", errors="replace").read()
pages = {name: Page(text) for name, text in texts.items() if name.endswith(".html")}

for name, text in sorted(texts.items()):
    if name.endswith((".html", ".css")):
        for link in re.findall(r"""url\(\s*["']?([^"')\s]+)""", text):
            leads(name, link)
    # Whole addresses anywhere in the text. (README.md explains how to change them.)
    if name.endswith((".html", ".css", ".js", ".txt", ".xml")):
        for link in re.findall(HOST + r"""[^\s"'<>()\[\]`]*""", text):
            link = link.rstrip(".,;:")
            if link.startswith(BASE):
                leads(name, link)
            else:
                bad.append(f"{name}: not an address of this site: {link}")
for name, page in sorted(pages.items()):
    for link in page.links:
        if not link.startswith(BASE):  # (those are done)
            leads(name, link)
    for block in page.data:
        try:
            json.loads(block)
        except ValueError as e:
            bad.append(f"{name}: JSON-LD: {e}")

print("\n".join(bad), file=sys.stderr, end="\n" if bad else "")
print(f"site: {len(bad) or 'no'} mistake(s) in {len(pages)} pages, {checked} links and {sum(len(p.data) for p in pages.values())} JSON-LD blocks")
sys.exit(bool(bad) or not pages)
