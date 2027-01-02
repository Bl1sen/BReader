# Midnight OLED redesign

## Why

The user picked look #5, "Midnight OLED", from the 20 alternate designs
(canvas: BReader alternate designs). They want the real app to look like it:
pure black, flat panels, one quiet blue highlight, and a floating bottom bar
in place of the sidebar.

## Goals

- The whole app (library, series pages, online pages, settings, reader bars,
  menus) uses the OLED look.
- A floating bottom bar replaces the sidebar for moving around the app.
- Shelves, categories and folders move to a row of tabs over the library.
- Every place the sidebar reached is still reachable, with the same labels.

## Non-goals

- No new features beyond the layout move and the colour setting.
- No change to the reader's own page layout, only the look of its bars.
- No theme picker: this replaces today's look.

## Anti-goals

- Anything the sidebar reached that can no longer be found.
- Text that fails contrast on black (body text stays 4.5:1 or better).
- The bar covering the last row of covers with no way to scroll past it.

## Constraints

- egui immediate mode; the app draws its own controls in `src/ui/theme.rs`.
- Window tests (`tests/window.rs`) find controls by their accessible labels.
- Clippy with `-D warnings`, fmt, and the full suite stay green.

## Approaches

1. **New look only, sidebar stays.** Small, almost all in `theme.rs`.
2. **New look plus bottom bar (picked).** Matches the mockup; moves the
   sidebar's contents to a bottom bar, a More menu and shelf tabs. Many
   window tests change.
3. Theme picker with both looks. Rejected: doubles every drawing path.

The user picked 2.

## The design, as agreed

### Look

- Page pure black. Panels and menus near-black (#0c0c0c), flat, with a 1 px
  grey border (white at about 12%). No glass sheen or blur.
- Text #ededed, secondary #c8c8c8, faint #a0a0a0.
- Main buttons white with black text. Other buttons dark with a grey border.
  The chosen item is dark grey (#1a1a1a) with white text.
- Highlights (unread counts, progress, focus ring) blue #7aa2ff.
- The existing "Colours from covers" setting (`Settings::follow`) now starts
  off, for everyone once: highlights stay blue unless it is turned on.

### Layout

- A floating bar centred at the bottom of every library page: **Library**,
  **Updates** (unread count), **History**, **Browse** (online sources),
  **More**. It is hidden in the reader. On narrow windows it shows icons only.
- **More** menu: **Downloads** (count), **Reading stats**, **Missing and
  duplicates** (count), **Profile: name** (switch or change profiles),
  **Settings** (with its shortcut).
- Under the search bar on the library page, a row of tabs: **All series**,
  **Reading**, **Unread**, **Finished**, then Plan to read, On hold and
  Dropped once a series has that status. Then two dropdowns:
  - **Categories**: each category with its count; **New category**;
    right-click a category to change or delete it.
  - **Folders**: Internet and each folder with counts; **Add a folder**;
    **Look for new chapters**; right-click a folder to remove it.
  When a category or folder is chosen, its dropdown shows its name.
- Pages opened from the bar have no back button. A series page (and the
  category editor, and the matcher) has a **Back** button in place of
  today's "Library" one.
- The narrow-window **Menu** button goes.
- "Making covers, 3 of 40" shows as a small label just above the bar.
- Content leaves room at the bottom so the bar never hides the last row.

### Tests

- Tests that clicked a sidebar row click the bar item, or More first
  (a helper does it).
- The narrow-window Menu tests become: the bar is there on a narrow window
  and More reaches Settings.
- New tests: the tabs, the Categories and Folders dropdowns, the More menu,
  and the colour setting starting off.

## Left to the builder

- Exact sizes, spacing and icon choice inside the bar and tabs.
- How the tabs row scrolls or wraps when it runs out of room.
- Whether the status tabs use the existing status icons.
