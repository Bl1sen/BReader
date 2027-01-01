# BReader

A manga and webtoon reader for Windows, made in Rust.

It opens folders of pictures, CBZ, CBR, 7z, PDF and EPUB, and never changes your files. Add the folder that holds your manga, drop a chapter on the window, or start the program with a path.

## What it does so far

- **A library** of covers. Each folder in your manga folder becomes a series; loose files are grouped by their names. It shows how far you are in each series, and "Continue reading" goes on at your page.
- **Colours from covers:** the window follows what you are reading.
- **Pages side by side**, read from right to left. Wide spreads stand alone, and they also show how the pages before them pair up. **O** shifts the pairs from the page you are on, and the chapter remembers it.
- **Panel by panel:** **P** fills the window with one panel after another, in reading order. Pages whose panels cannot be told apart are shown whole.
- **Webtoons** open as one long strip by themselves, with auto-scroll.
- **Sharp scaling, border cropping and a magnifier.**
- **Your place** is kept for every chapter, and the next volume in the folder follows.
- **Chapter after chapter:** the next chapter is loaded before you reach it, from your files and from online sources, and follows like one more page. Webtoons go on in the same strip, and you can go back the same way. "Continue to the next chapter" in the settings or the display options turns it off.

- **Tabs and windows:** right-click a chapter to open it in a new tab or window, or click it with the middle mouse button. **M** moves a window to your other screen.
- **Reading stats:** your time and pages by day, by month and of all time, and what you read most. They stay on your PC.
- **Online sources:** add the link of an extension store, the same kind that Mihon uses, and install sources from it. Search one of them or all at once, read chapters, and add series to your library. "Check for new chapters" on the page of a series asks its source again. Pinned sources come first and can be searched on their own. The app comes without any store or source.
- **Downloads:** save chapters of online sources as CBZ files in your folder, as `Source/Series/Chapter1.cbz`. They open from there, without the internet, and share one place with the chapter online. If two groups translated the same chapter, the names say who: `Chapter1 [Group].cbz`. Downloads go on after a restart.
- **Translators:** choose whose translations are shown and read on with, for online series and for your own files. For files it comes from ComicInfo.xml or from names such as `[Group] Title 1.cbz`.
- **Details of each series:** authors, genres, a description and more, read from your files (ComicInfo.xml and EPUB) and looked up at [AniList](https://anilist.co). Only the titles of your series are sent, one every few seconds. "Look up details" in the settings turns it off. AniList's cover stands in where the first page is not one. Series from online sources use its cover too, and you can change back to the source's on their page.
- **Search and categories:** `genre:comedy -is:finished year:1990-2005 author:"Some Name"`, with small typing mistakes forgiven. Any search can be saved as a category that fills itself, and a right-click puts a series into one by hand.
- **Profiles**, each with its own manga and categories. Choose one at the top of the shelves. A right-click puts a series into one or several, and the settings do the same for whole folders. Your place in each chapter and your stats are shared.
- **Several at once:** point at a cover and click the circle in its corner, or the circle beside a chapter, to select it. Then click others, or hold **Shift** for all in between. **Ctrl+A** selects everything shown and **Esc** nothing. The bar below marks them as read, puts series into categories or profiles, rates them, and downloads chapters or deletes their files.
- **Your rating:** up to 5 stars for a series, in halves. 0 stars is a rating too, and not the same as no rating. Sort by it, or search with `stars:>3.5` and `is:unrated`.
- **Missing and duplicates:** gaps in your volumes and chapters, and chapters that are there twice. A chapter split into parts, such as 3.1 and 3.2, counts as chapter 3. "Hide" puts an entry away at the end of the page, and "Ignore" removes it from the list for good. Your files are never deleted.
- **Updates itself:** new versions are downloaded in the background and used from the next start. "Updates" in the settings turns this off.
- **Backups from Mihon:** "Import a backup" under "Library" in the settings, or drop the `.tachibk` file on the window. It brings in series, chapters, categories and how far you read. Combine it with your library, replace your library with it, or import it as a new profile and keep the others as they are. The library is saved first, and "Go back" brings it back. Sources whose extensions are missing are listed under "Online sources".
- **Your own buttons** for keyboard, mouse and Xbox controller. The library works with a controller too.

"Settings" at the bottom of the left menu, or **Ctrl+,**, opens all settings: reading, look, library folders, profiles, online sources and shortcuts. The search at their top, or **Ctrl+F**, finds a setting by its name or a similar word and takes you to it. **K** goes straight to the shortcuts.

AVIF and JPEG XL pages cannot be shown yet. The reader says so on the page.

Some sites check your browser first (Cloudflare). Then a small window opens, you complete the check there yourself, and the app goes on with that session. "Open its site" on the page of a source opens the same window, for example to sign in. It uses the WebView2 that comes with Windows. The sessions are kept in your folder, and "Forget site sessions" in the settings clears them. Some sites turn the app away even after their check.

Some sources need a browser of their own, to run a site's scripts. They get a hidden one, with the same WebView2 and site sessions as the check window. If such a source wants you to do something on its page, such as sign in, its window shows itself, and closing it goes back. Online sources have one limit so far: there are no search filters.

Keep the `runner` folder next to `BReader.exe`. It runs the extensions. Extensions are programs made by other people, so only add stores you trust.

## Getting it

Download `BReader.zip` from [the newest release](https://github.com/Bl1sen/Manga-Reader-Downloads/releases/latest), unzip all of it, and start `BReader.exe`. Keep it in a folder of your own, not in `C:\Program Files`, where the app may not change its own files.

Every change on `main` becomes a release there, made by `.github/workflows/windows.yml` with the secret `DOWNLOADS_TOKEN`: a fine-grained key that may write the contents of that repository only. Publishing fails once the key has expired, until a new one is stored.

Each release also has `Manga-Reader.zip`, which is what the app downloads to update itself. It holds the app as `manga-reader.exe`, the name copies from before BReader look for. An update puts it in place of the running app, whatever that is called, so a copy that was once Manga Reader keeps its old file name and its shortcuts.

## Building

```powershell
cargo run --release
```

Online sources also need the program in [runner](runner/README.md), which is built on its own with JDK 17 or newer.

This needs the Rust toolchain and Visual Studio's "Desktop development with C++". Tests run with `cargo test`; those in `tests/window.rs` draw the real window and save screenshots to `target/tmp/screens`.

## Where things are saved

At the first start, the app asks for one folder and keeps everything there. "Change save folder" in the settings moves it later. Your manga stays where it is.

| In your folder | Holds |
|---|---|
| `manga-reader.db` | Settings, library, progress, ratings and reading time |
| `covers.db` | Covers. It can be deleted; they are then made again |
| `online` | Installed extensions and their settings |
| `library-copies` | The library as it was before each import |
| A folder for each source | Downloaded chapters |

Two things are elsewhere. `%LOCALAPPDATA%\BReader\folder.json` only says where your folder is, so that a new version of the app finds it too. Pages of an open CBR, 7z or online chapter are in Windows' temporary folder until you close it.

The app was called Manga Reader before. It still finds your folder through `%LOCALAPPDATA%\Manga Reader\folder.json`, writes that down under the new name, and leaves the old note for older copies. Your folder does not move, and the library keeps its name `manga-reader.db`. Versions older than that kept everything in `%LOCALAPPDATA%\Manga Reader`. It moves when you choose your folder.

## How it is put together

| Part | Holds |
|---|---|
| `src/book` | Opening every kind of chapter as a list of pages |
| `src/pairing.rs` | Which pages belong side by side, and what a webtoon looks like |
| `src/panels.rs` | Finding the panels of a page and their order |
| `src/crop.rs`, `src/picture.rs` | Finding borders, decoding and scaling |
| `src/loader.rs` | Background threads that prepare what is on screen |
| `src/shelf.rs` | Working out series and volumes from folders and names |
| `src/online` | Online sources. `runner.rs` talks to the program that runs extensions, `browser.rs` and `window.rs` are the window for site checks, `bridge.rs` and `webviews` the hidden browser of extensions |
| `src/downloads.rs` | Downloading chapters in the background, and the names of their files |
| `src/library.rs` | The library, and the thread that keeps it up to date |
| `src/about.rs`, `src/online/catalogue.rs`, `src/scout.rs` | Details of a series: what they are, asking AniList, and doing so in the background |
| `src/profiles.rs` | Which series, folders and categories are in which profile |
| `src/search.rs` | The language of searches and categories |
| `src/finder.rs` | Missing volumes and duplicates |
| `src/covers.rs` | Making and keeping covers |
| `src/mihon.rs`, `src/mine.rs`, `src/store/import.rs` | Reading backups of Mihon, what belongs to the open profile, and importing and going back |
| `src/home.rs` | The folder everything is saved in, and moving it |
| `src/store.rs` | Settings, progress and what is in the library |
| `src/update.rs` | Getting new versions, and putting them in place at the next start |
| `src/ui` | The windows. `pane.rs` is one window with its tabs, `select.rs` selecting several things at once, `everywhere.rs` the search in many sources, `settings.rs` the settings page, `settings/find.rs` the search in it, `controls.rs` the shortcuts, and `pad.rs` the controller |

RAR files are read with [UnRAR](https://www.rarlab.com/rar_add.htm), whose licence does not allow using its code to make a RAR-compatible archiver.
