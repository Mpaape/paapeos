# paapeOS site

The public page of paapeOS, published with GitHub Pages from this folder.

Plain HTML and CSS. No framework, no build step and no JavaScript.

| Path | What it is |
|---|---|
| `index.html` | English (default) |
| `pt/index.html` | Portuguese (pt-BR) |
| `es/index.html` | Spanish |
| `assets/site.css` | All styles. Dark by default, light from `prefers-color-scheme` |
| `assets/og.png` | Social preview image, 1200×630 |

The three pages carry the same content: when you change one, change the other
two. All links and asset paths are relative, so the site works under the
project path. `.github/workflows/pages.yml` publishes it on every push to
`main` that touches `site/`.

Preview: `python3 -m http.server 8000 --directory site`.
