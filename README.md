# Abstract Studio

A better GUI version of my old project Photomosaic.

Turns photos into art: paint, drawing, comic, craft, glitch and geometric looks. Rust + egui, plain algorithms, no AI model.

## Run

```powershell
cargo run --release
```

or double-click `target\release\abstract-studio.exe`. Open or drop in a photo; the arrows step through its folder.

* **Looks**: every look drawn small on your photo. Click one.
* **Adjust**: fine-tune the five parts; *Reset* puts one part back to the look.
* **Mix**: borrow one part of another look, or lay a second look on top.
* **Save** writes to `outputs/studio/` and never overwrites. *Export...* has size, SVG and other folders.

Ctrl+O open, Ctrl+S save, Ctrl+Z / Ctrl+Y undo and redo, scroll to zoom, drag to move, hold Space to see the photo.

Clicking a look resets the settings to that look. It keeps the seed, working size and backdrop detection;
tick *Keep my colours when switching looks* to keep the colours too.

## How it works

Every look is only a set of choices for five components, so any two looks can be combined.

| Component | Choices |
|---|---|
| 1. Geometry | triangles, curved shards, organic regions, crystals, wireframe, line art, smooth photo, brush strokes, threads, dots, halftone, tiles, sketch, cross-hatching, flow lines, ridge lines |
| 2. Colour | palettes, colour reduction, brightness steps, contrast, watercolour pigment (wash, pooling) |
| 3. Texture | paper, canvas, bristles, glass, cracks, grain |
| 4. Lighting | relief, gloss, cast shadow, glow, vignette |
| 5. Composition | ink outlines, wobble, swirl, kaleidoscope, bare paper margin, glitches (TV, VHS, digital, radio) |

All sizes are in px per 1000 px of the long side, so the preview matches a large export.

## Looks

| Group | Looks |
|---|---|
| Paint | Watercolour, Ink & watercolour, Gouache, Oil painting, Palette knife, Impressionism, Pointillism, Old fresco |
| Drawing | Pencil, Coloured pencil, Charcoal, Chalkboard, Pen hatching, Engraving, Ink stippling |
| Comic | Cartoon, Anime, Comic print, Manga, Pop art, Paper cut-out |
| Craft | Mosaic, Stained glass, Embroidery, Origami, Hexagon tiles, Toy bricks, Pixel art |
| Digital | Neon stippling, Neon lines, Wireframe, Blueprint, Flow lines, Ridge lines, Halftone, TV / VHS / Data / Radio glitch, Kaleidoscope |
| Shapes | Smart low poly, Feathers, Painted shapes, Crystal |
| Old scripts | the looks of the original scripts |

Cartoon and Anime flatten colours and draw outlines. They do not redraw faces; that needs a trained model.

## Mixing looks

* **Second look**: lay another look on top, with an amount, a blend mode, and a mask (shadows, highlights, details,
  subject, right half, patches...). Example: watercolour + stained glass.
* **Take one part from another look**: for example oil paint geometry with the texture of embroidery.

To add a look, add one entry to `LOOKS` in `src/looks.rs`; the app and the command line pick it up.

## Colours

* **Original** – the photo's colours.
* **Image colours** – the photo reduced to its N main colours.
* **Palette (nearest / gradient / remix)** – map onto a palette: a preset, colours taken from the image, or your own
  (paste 2–16 hex colours like `#1a1033 #e1497b #ffd166`).

## Command line

```powershell
abstract-studio render in.png out.png look=watercolor mix=stainedglass mix_amount=0.6
abstract-studio render in.png out.png look=oil texture_from=embroidery relief=0.6 size=3000
abstract-studio render in.png out.png style=curved palette=ocean min_size=8 max_size=70
abstract-studio looks in.png folder size=1200     # every look, one file each
abstract-studio help                              # all settings
```

Outputs can be `.png`, `.jpg` or `.svg`. SVG holds the drawing only (no texture, lighting, composition or mixing), and
looks made of pixels, such as watercolour and halftone, can't be saved as SVG.

## Build notes

This PC has no Visual Studio C++ tools, so the project uses the GNU Rust toolchain (`rust-toolchain.toml`) with
Rust's bundled linker (`.cargo/config.toml`). With Visual Studio installed you can delete both files.

The program icon is `assets/icon.ico`; `build.rs` says how to change it.

## Themes

**Theme** at the top right: System (dark or light, like Windows), Dark, Light, Transparent (blurred glass) and Mica
(Windows 11). Only the window around it can be see-through; the picture is always solid. The colours are in
`src/theme.rs`, the window effects in `src/backdrop.rs`.

## Staying light

* The window is drawn by the CPU (`src/soft.rs`), only where something changed: no GPU use, no driver memory.
* It sleeps until there is input (`src/window.rs`).
* Look thumbnails are drawn only when they are on screen.
* After 10 seconds without work, everything that can be computed again is freed.
