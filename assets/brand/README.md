# Pixust brand assets

The mark is a letter P made of squares, packed at the top and breaking up into dust at the bottom (pixel + dust), under a cyan to blue to violet gradient.

| File | Use |
|---|---|
| `pixust-mark.svg` | Large icon (96 px and up) |
| `pixel/pixust-mark-N.svg` | Pixel-aligned versions for 16 to 64 px, with whole-pixel squares at least 1 px apart; 16 and 20 px use a 4×4 P |
| `pixust-logo.svg` | Stacked: mark above the name |
| `pixust-logo-horizontal.svg` | Horizontal: the mark is the P, followed by "ixust" on the same baseline as the lowest dust |
| `*-dark.svg` | For dark backgrounds |
| `pixust-wordmark.svg` | The name; the dot of the i is a gradient square |
| `pixust.ico` | The icon embedded in both programs (resource ID 1) |

Apart from the hand-written `pixust-wordmark.svg`, these files are generated: do not edit them. Change `scripts/icon/gen-mark.pl` (large mark) or `scripts/icon/gen-pixel.pl` (small sizes), run `pwsh scripts\make-icon.ps1` (needs Perl and ImageMagick), and rebuild.
