# PDF.js

The reader of PDF of the explorer of the files is **PDF.js** by Mozilla
(<https://mozilla.github.io/pdf.js/>, the package `pdfjs-dist`), version
**6.5.438**, under the Apache License 2.0, whose text is in `LICENSE` beside this
file. The files are as they were published:

| Here | In the package |
|---|---|
| `pdf.min.mjs`, `pdf.worker.min.mjs` | `legacy/build/`, for the webviews of older telephones |
| `jbig2_nowasm_fallback.js`, `LICENSE_JBIG2`, `LICENSE_PDFJS_JBIG2` | `wasm/`: the pages of a scanner in black and white |
| `openjpeg_nowasm_fallback.js`, `LICENSE_OPENJPEG`, `LICENSE_PDFJS_OPENJPEG` | `wasm/`: pictures in JPEG 2000 |

The decoders are those without WebAssembly, since the policy of the pages lets
none run. The tables of older East Asian encodings (`cmaps`) are not here: a
document that relies on them shows some of its text wrong, and can be downloaded.

A new version takes the place of these files, with its number above. The names are
those PDF.js asks for.
