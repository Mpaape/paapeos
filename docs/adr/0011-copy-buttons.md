# 11. Copy buttons, revealed by the page's one script

Date: 2026-12-15. Status: proposed. Amends [ADR 5](0005-installable-app-and-service-worker.md).

## Context

ADR 2 renders every page on the server and ships no script; ADR 5 allows one small script, `/assets/pwa.js`, that only registers the service worker, and says that any further script needs a new record.

The machine pool adds pages where the reader has to carry text from paapeOS to somewhere else: the one-line command that joins a machine to the pool, with its single-use enrolment token, and the configuration snippets of "not configured" notices. On a phone, selecting a long line inside a scrolling `<pre>` by hand is slow and easy to get wrong, and a token cut short fails only later, on the other machine. Every browser can copy text, but only from a script: there is no HTML element or attribute that writes to the clipboard.

## Decision

`/assets/pwa.js` also turns on copy buttons. It stays the one script a page loads, hand-written, with no dependency, served by paapeOS and embedded in the binary.

- The server draws the text to copy as before, as a `<pre><code>` inside a `div.code-box`, followed by a `<button type="button" data-copy hidden>` with the translated label and, in `data-done`, the translated word that confirms the copy. The button is `hidden` in the markup.
- The script shows those buttons only when the browser can copy: the asynchronous clipboard in a secure context (HTTPS or `localhost`), or else the older `document.execCommand("copy")`, which still works over plain HTTP on a home network.
- A press copies the `textContent` of the box's `<code>`, nothing else, and shows the confirmation for two seconds; the label is in an `aria-live` region, so a screen reader hears it. When the browser refuses, the text is left selected to copy by hand.
- The script reads nothing from the server, sends nothing, keeps nothing and builds no markup. It never reads the clipboard.

Everything else in ADR 2 and ADR 5 stands: pages are complete HTML, and a page works the same with script turned off, in an old browser or over plain HTTP. Without the script the button stays hidden and the text is still there to select. The content security policy does not change (`script-src 'self'`, no inline script or style).

## Consequences

- Joining a machine from a phone is one press and one paste, without a token cut short.
- The one script grows from about ten lines to about ninety, still small enough to read in one sitting. Its two parts are independent: one failing does not stop the other.
- A copy button is a generic piece of the renderer: any block that carries `code` gets one, not only the pool's.
- Writing to the clipboard needs a user gesture in every browser, so the script cannot write anything the reader did not ask for. It only copies what is already on the page, which the reader could copy by hand, so it adds no new trust in the server.

## Alternatives

- **No button, select by hand.** Keeps ADR 5 as it is, but long tokens on phones are the case this solves.
- **A second script file.** Two requests and two files to review for one small behaviour; one file keeps the rule "one script, read it in one sitting".
- **A `<textarea readonly>` to select from.** Selecting is still by hand, and a text area that looks editable invites changing the command.
- **Show the button always, failing without script.** A button that does nothing without script breaks ADR 2's promise that every page works the same without it.
