# Pagetrim

Crops the pages of PDF files, for example to read them on small screens. Pages can be cropped all
together, odd and even ones separately, or one by one. A page with several crop areas becomes
several pages, in the order of the areas.

Based on the idea of the [original PDF Scissors](https://github.com/abdullah-mazed/pdfscissors) by
Abdullah Al Mazed.

## Build and run

Rust 1.95 or later is required.

    cargo run --release -- [-e] [FILE]

`FILE` is opened with the default options; `-e` shows the open dialog, starting in the directory of
`FILE`.

## Use

1. Open a file and choose which pages are cropped together. If there are several, they are shown
   stacked, so that one can see what is on any of them.
2. Draw crop areas. Select one to move, resize or split it, or to enter its position and size in
   points at the bottom.
3. *Arrange* aligns areas and gives them the same width, height or both. It applies to all areas shown,
   or to several selected ones: click further areas with Shift held down. Areas are aligned with the one
   selected first, which has handles, and get the size of the largest.
4. To fill the screen of a reader, tablet or phone, choose it at the bottom. Crop areas then keep its
   proportions, upright or in landscape.
5. *Crop & Save* writes all pages; those without an area are kept as they are. *Crop & Save Current
   Selection* writes the selected area of the current page only.

Crop areas are saved automatically and are there again when the same document is opened, even if it was
moved or renamed. Every way to group the pages has crop areas of its own. *Save Crops* in the file menu
writes them to a file, and *Restore Crops* reads them, also for other documents.

Cropping changes what is visible. What is outside of the areas remains in the file.

Files that need a password are supported; the result is not encrypted. If a file does not permit
changes, its owner password is required.

Settings are stored in `~/pagetrim/pagetrim.properties` and crop areas in `~/pagetrim/crops`. The
latter tell documents apart by a checksum and contain no names.

## Code

| File | Contents |
| --- | --- |
| `src/app.rs` | user interface |
| `src/crops.rs` | saving and restoring crop areas |
| `src/document.rs` | an open document and its images |
| `src/editor.rs`, `src/geometry.rs`, `src/page_group.rs` | crop areas and how they are edited |
| `src/pdf.rs`, `src/repair.rs` | reading PDF files and writing cropped ones |
| `src/ratio.rs` | proportions of screens and pages |
| `src/render.rs` | page images, stacked views and thumbnails |
| `src/settings.rs` | settings |
| `src/theme.rs` | colors, fonts and buttons |

`cargo test` runs all tests. If `PAGETRIM_SCREENSHOTS` is set to a directory, images of the user
interface are stored there.

## License

Copyright (C) 2026 Matthias Bilger

Pagetrim is free software: you can redistribute it and/or modify it under the terms of the
[GNU Affero General Public License](LICENSE), version 3, as published by the Free Software Foundation.
It comes without any warranty.
