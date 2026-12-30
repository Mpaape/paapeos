# GlassKit

`glasskit.min.css` is the stylesheet of **GlassKit** by Jungherz GmbH
(<https://github.com/JUNGHERZ/GlassKit>, the package `@jungherz-de/glasskit`),
version **1.50.0**, under the MIT License, whose text is in `LICENSE` beside
this file. It is as it was published: nothing was changed or cut.

The shell takes from it the controls of the launcher: the search field, the
choice of a part and what is said when nothing was found. `../launcher.css`
gives them the colours of the theme and the shapes of paapeOS. Of the package's
own scripts none is used.

The server gives it at an address with its version in it, which a browser keeps
for a year (`GLASSKIT` in `src/shell/mod.rs`): a new version needs a new name
there. The policy of the pages lets no picture written as `data:` through, and
the package holds four, for controls the shell does not use.
