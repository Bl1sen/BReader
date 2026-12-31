# Manga Reader PC

A manga and webtoon reader for Windows, made in Rust.

It opens folders of pictures, CBZ, CBR, 7z, PDF and EPUB, and never changes your files. Drop a book on the window, or start the program with a path.

## What it does so far

- **Pages side by side**, read from right to left. Wide spreads stand alone, and they also show how the pages before them pair up. **O** shifts the pairs from the page you are on, and the book remembers it.
- **Webtoons** open as one long strip by themselves, with auto-scroll.
- **Sharp scaling, border cropping and a magnifier.**
- **Your place** is kept for every book, and the next volume in the folder follows.

Press **K** for all shortcuts.

AVIF and JPEG XL pages cannot be shown yet. The reader says so on the page.

## Building

```powershell
cargo run --release
```

This needs the Rust toolchain and Visual Studio's "Desktop development with C++". Tests run with `cargo test`; those in `tests/window.rs` draw the real window and save screenshots to `target/tmp/screens`.

Your settings and progress are in `%LOCALAPPDATA%\Manga Reader\manga-reader.db`.

## How it is put together

| Part | Holds |
|---|---|
| `src/book` | Opening every kind of book as a list of pages |
| `src/pairing.rs` | Which pages belong side by side, and what a webtoon looks like |
| `src/crop.rs`, `src/picture.rs` | Finding borders, decoding and scaling |
| `src/loader.rs` | Background threads that prepare what is on screen |
| `src/store.rs` | Settings and progress |
| `src/ui` | The window |

RAR files are read with [UnRAR](https://www.rarlab.com/rar_add.htm), whose licence does not allow using its code to make a RAR-compatible archiver.
