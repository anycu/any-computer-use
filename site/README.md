# The website

Plain static files, no build step: open `index.html`. It loads nothing from another server.

**Its public address** is written as `https://anycu.github.io/any-computer-use/` in every page's head, `404.html`, `llms.txt`,
`robots.txt` and `sitemap.xml` (search engines want whole addresses). Links between pages are relative. That address is
GitHub Pages' own for this repository. To change it everywhere, change `BASE` in
`tests/site/check.py` and run this in this folder:

```bash
grep -rl 'https://anycu.github.io/any-computer-use/' --exclude=README.md . | xargs perl -pi -e 's|\Qhttps://anycu.github.io/any-computer-use/\E|https://new.example/|g'
```

**How it gets online:** a push to `main` that changes this folder runs [site.yml](../.github/workflows/site.yml), which puts it on
GitHub Pages. First it runs `python3 tests/site/check.py`: every link must lead to a file or an anchor that exists. Run it
before you push.

**The film:** put `real.mp4` and its first picture `real.jpg` in `assets/`, then take `hidden` off `<section id="real">` in
`index.html`.

**The desk** is `assets/desk.js`; its windows are ordinary elements in `index.html`, their places in `assets/style.css`
(three sizes: 1280 and 820 wide, scaled to the page, and a phone's). The install boxes are `assets/site.js`. A question changed on the page is
changed in the JSON-LD in its head too.

## The agents' icons
`assets/agents/` holds one icon for each agent in the moving rows, from its maker's own website or app. They belong to their
makers ([THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)); an agent without one (Muse Code) shows its first letter.
`site.js` repeats each row so that it runs without a gap, and draws the visitor's pointer as an AnyCU cursor.
