# The map of the lens

Eight pictures, four corners and four edges, that say how far each point of the
rim of a piece of glass moves what is behind it: red across, blue down (128 is
not at all), and green how much of the sharp edge shows. `../lens.js` puts them
in an SVG filter, stretched to the size of each piece.

The curve is that of **liquid-glass** by Archis Vaze
(<https://github.com/archisvaze/liquid-glass>), under the MIT License, whose
text is in `LICENSE` beside this file: Snell's law over a convex rim, for a
glass of index 1.5. Its function `calculateRefractionProfile` was run once,
outside the browser, and what it gave was cut in pieces here. None of its code
is shipped.
