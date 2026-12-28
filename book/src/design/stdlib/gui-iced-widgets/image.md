# Image

![iced Image example window](screenshots/image.png)

Use `frame.image_fill(pixels, width, height)?` for photographs up to 2,048 × 2,048 pixels. It fits the available space while preserving aspect ratio. In a vertical viewport it fills the column width and derives the height from the photograph. Wrap it in a mouse area to handle clicks. Both image methods share the pixel budget and input format.

Use `frame.image_rgba` for fixed scaling. Display row-major RGBA bytes with straight alpha. The snapshot copies the pixels before the view returns. Width and height must each be 1–256 pixels, with four bytes per pixel. All RGBA images together may use up to 32 MiB per frame (128 images at 256 × 256). Text has a separate 262,144-byte budget. Scale is 1–16 logical pixels per source pixel (nearest neighbor). This binding does not decode files or fetch URLs.

From `examples/gui/iced_widgets`, run `plenty run --bin image`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/image.plenty}}
```
