# Midnight OLED Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give BReader the Midnight OLED look and replace the sidebar with a floating bottom bar, a More menu and shelf tabs.

**Architecture:** Colours and the shared controls live in `src/ui/theme.rs`, so the look changes there. The sidebar (`Page::shelves` in `src/ui/library.rs`) is split into a bottom bar with a More menu (new `src/ui/dock.rs`) and a tabs row with Categories and Folders dropdowns (new `src/ui/tabs.rs`). The library page's content area loses the left sidebar column and gains bottom room for the bar.

**Tech Stack:** Rust 2024, eframe/egui 0.38, egui_kittest window tests.

**Spec:** `docs/superpowers/specs/2027-01-02-oled-redesign-design.md`

## Global Constraints

- Page #000000; panels and menus #0c0c0c with a 1 px border at white 12%; no sheen, no blur glow.
- Text #ededed, soft #c8c8c8, faint #a0a0a0; chosen item #1a1a1a with white text.
- Main buttons white (#ededed) with black text; other buttons dark with a grey border.
- Highlight blue #7aa2ff (`theme::ACCENT`); text on it black.
- Labels kept exactly: "All series", "Reading", "Unread", "Finished", "Updates", "History", "Downloads", "Reading stats", "Missing and duplicates", "Settings", "New category", "Add a folder", "Look for new chapters", "Internet", and profile button "Profile {name}".
- New labels exactly: bar items "Library", "Updates", "History", "Browse", "More"; dropdowns "Categories", "Folders"; back button "Back".
- `cargo fmt --check`, `cargo clippy --locked --release --all-targets -- -D warnings` and the full suite pass.

## Review Focus

1. Many categories or folders: the tabs row and dropdowns must still show all of them (dropdown scrolls).
2. The bar over the last row of covers, or over the last item on Updates, History, Downloads, Settings pages: content must scroll clear of it.
3. Narrow window (720 px): bar and tabs fit inside the window; nothing off-screen.
4. A category or folder deleted while chosen: falls back to All series, as today.
5. Escape/back (`Page::back`) still closes pages in the same order with no sidebar state.

---

### Task 1: The OLED look

**Files:**
- Modify: `src/ui/theme.rs` (colours, `install`, `glass`, `drop`, `button`, `chip`, `icon_button`, `focus`, `switch`, `knob`)
- Modify: `src/store.rs` (`Settings::follow`)
- Modify: `src/ui/home.rs:262`, other `Color32::from_rgb` uses in `src/ui` that assume the amber look
- Test: `src/ui/theme.rs` tests, `src/store.rs` tests

**Interfaces:**
- Produces: `theme::PAGE`, `TEXT`, `SOFT`, `FAINT`, `ACCENT`, `ON_ACCENT`, new `pub const PANEL: Color32` (#0c0c0c), `pub const LINE: Color32` (white 12%), `pub const CHOSEN: Color32` (#1a1a1a); `glass()` keeps its signature but paints a flat panel.

- [ ] **Step 1: Write failing tests**
  - `theme::tests::oled_colours`: `PAGE == Color32::BLACK`, `ACCENT == Color32::from_rgb(122,162,255)`, contrast(TEXT, PAGE) ≥ 4.5, contrast(FAINT, PAGE) ≥ 4.5, contrast(ON_ACCENT, ACCENT) ≥ 4.5 (use or add the contrast helper the existing glass test uses).
  - `store::tests::cover_colours_start_off`: `Settings::default().follow == false`; and a saved settings JSON with `"follow": true` loads with `follow == false` (the field is renamed in serde to `cover_colours`, so the old key is ignored once).
- [ ] **Step 2: Run** `cargo test --lib oled_colours cover_colours_start_off` — Expected: FAIL.
- [ ] **Step 3: Implement** the constants; `install` sets panel/window fill to PANEL, window stroke LINE, widget visuals to the OLED greys; `glass` paints PANEL + LINE stroke, no sheen, a plain dark shadow at most; `drop` paints CHOSEN; `button(main = true)` fills TEXT with black text, otherwise PANEL + LINE; chips and switches use CHOSEN/ACCENT; focus ring ACCENT. In `store.rs`: `#[serde(rename = "cover_colours")] pub follow: bool`, default `false`. Settings page label stays "Colours from covers".
- [ ] **Step 4: Run** the two tests, then `cargo test --test window` — Expected: PASS (update any window test that asserted the old default of `follow`).
- [ ] **Step 5: Commit** `git commit -m "Midnight OLED look"`.

### Task 2: Bottom bar and More menu

**Files:**
- Create: `src/ui/dock.rs`
- Modify: `src/ui/mod.rs` (module), `src/ui/library.rs` (remove sidebar column, `side`, `ROOMY`/`SIDE` use, Menu button; draw the dock; bottom room)
- Test: `tests/window.rs`

**Interfaces:**
- Produces: `pub enum Place { Library, Updates, History, Browse }`; `pub enum Chosen { Go(Place), Downloads, Stats, Finder, Profiles, Settings }`; `pub fn show(ui: &mut Ui, window: Rect, now: Option<Place>, counts: Counts, settings: &mut Settings) -> Option<Chosen>` with `pub struct Counts { pub updates: usize, pub downloads: usize, pub found: usize }`; `pub const HEIGHT: f32` (room content leaves at the bottom). The profile entry reuses `profiles::button` logic inside the More menu ("Profile {name}").
- Consumes: `theme::glass`, `theme::icon_button`, `profiles::button`.

- [ ] **Step 1: Write failing window tests**
  - Add helper `fn more(window: &mut Harness<'_, App>, label: &str)`: clicks "More", runs steps, clicks `label`.
  - `the_bottom_bar_reaches_every_page`: small library; click "Updates" → Updates page; "History" → History page; "Browse" → online sources page; "Library" → All series grid; `more(..,"Downloads")`, `more(..,"Reading stats")`, `more(..,"Missing and duplicates")`, `more(..,"Settings")` each open their page; "Menu" is not there.
  - Rewrite the narrow-window test (`library small`, line ~560): at 720 px every bar item's rect is inside 0..720, and `more(..,"Settings")` opens Settings.
- [ ] **Step 2: Run** `cargo test --test window the_bottom_bar small` — Expected: FAIL.
- [ ] **Step 3: Implement** `dock.rs` and wire it in `Page::show`: content rect spans the full width minus EDGE; `dock::show` is drawn last; its `Chosen` maps to the same actions the sidebar rows did (`Wish::ask(pane::Wish::Updates)`, `History`, `self.online.open()`, `self.downloading = true`, `Stats`, `self.finder = true`, `Wish::Profiles`, `Wish::Do(Action::Options)`). Pages give `dock::HEIGHT` room at the bottom (pass it through the existing `size`/`top` tuples or add bottom padding to their scroll areas). Narrow windows: icons only under 760 px, labels kept as accessible names. Remove `side`, `Page::back`'s side branch and the Menu button.
- [ ] **Step 4: Update existing window tests** that clicked sidebar rows: use the bar item or `more(..)`. Run `cargo test --test window` — Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "Bottom bar and More menu in place of the sidebar"`.

### Task 3: Shelf tabs with Categories and Folders

**Files:**
- Create: `src/ui/tabs.rs`
- Modify: `src/ui/library.rs` (draw tabs under the top bar on the All-series view; delete `Page::shelves`; `all()` starts below the tabs)
- Test: `tests/window.rs`

**Interfaces:**
- Produces: `pub enum Chosen { Shelf(Shelf), NewCategory, ChangeCategory(usize), AddFolder, Scan, RemoveFolder(u32) }`; `pub fn show(ui: &mut Ui, area: Rect, now: Shelf, library: &Library, settings: &Settings) -> Option<Chosen>`; `pub const HEIGHT: f32`.
- Consumes: `on_shelf`, `Shelf`, `Status`, `Edit::new/of`, `pane::Wish::Pick(Picking::Library)`, `pane::Wish::Scan`, `pane::Wish::RemoveFolder`.

- [ ] **Step 1: Write failing window tests**
  - `shelves_are_tabs`: a library with a finished series; click tab "Finished" → only it shows; click "All series" → all show. Status tab "Plan to read" appears only once a series has that status.
  - `categories_and_folders_are_dropdowns`: click "Categories" → "New category" shows; make category "Shelf" with one series; click "Categories" then "Shelf" → only that series, and the dropdown's label reads "Shelf"; right-click "Shelf" in the dropdown → "Change or delete". Click "Folders" → "Add a folder", "Look for new chapters" and the folder's row with its count.
  - Replace the fold test (line ~2588, "Show categories"/"Hide folders"): delete it; the folds no longer exist (`fold_categories`/`fold_folders` stay in `Settings` for saved files but are unused).
- [ ] **Step 2: Run** `cargo test --test window shelves_are_tabs categories_and_folders` — Expected: FAIL.
- [ ] **Step 3: Implement** `tabs.rs`: tabs as chips in one row (scrolls horizontally when too long), then the two dropdown buttons opening `egui::Popup::menu` lists that scroll past ~12 rows. Map `Chosen` to `self.choose`, `self.change(Edit::new(""))`, `self.change(Edit::of(..))`, and the pane wishes. A chosen category or folder that no longer exists falls back to `Shelf::All` (existing check in `all()`).
- [ ] **Step 4: Update** the remaining window tests that used sidebar shelves, categories or folders. Run `cargo test --test window` — Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "Shelves, categories and folders as tabs over the library"`.

### Task 4: Back button and cover progress

**Files:**
- Modify: `src/ui/library.rs` (`Page::bar`, where "Making covers" was drawn)
- Test: `tests/window.rs`

- [ ] **Step 1: Write failing window test** `back_leaves_a_series`: open a series, no button "Library" in the top bar except the dock item (exactly one "Library" label); click "Back" → the grid. Open Updates from the bar: no "Back" button.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement**: in `bar()`, pages reached from the dock show only their title; series page, category editor and matcher show "Back" (matcher's Back keeps closing only the matcher). Draw "Making covers, {done} of {all}" with its thin progress line just above the dock, centred.
- [ ] **Step 4: Update** tests that pressed the top-bar "Library" to go back (they now press "Back", or the dock "Library"). Run `cargo test --test window` — Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "Back button on series pages; cover progress over the bar"`.

### Task 5: Whole check

- [ ] `cargo fmt --check` — Expected: no output.
- [ ] `cargo clippy --locked --release --all-targets -- -D warnings` — Expected: no warnings.
- [ ] `MANGA_NEEDS_RUNNER=1 cargo test --locked --release --no-fail-fast` — Expected: all pass (the known flaky `a_check_window_and_hidden_views_share_the_folder` is rerun alone if it fails).
- [ ] Look at the saved window pictures from `picture(..)` (library, library small, a series, settings, reader) and check the look against the mockup.
