# Search Your Sources From The Library Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** When the library search finds nothing, offer to search all or pinned online sources for its words.

**Architecture:** `search::words(text)` takes the plain words out of a library search. The library's
empty-search message gets an offer line; a click sets `settings.only_pinned` and asks the online
pane to open its search in many sources with those words.

**Tech Stack:** Rust, egui 0.38, egui_kittest window tests.

**Spec:** docs/superpowers/specs/2027-01-01-search-sources-design.md

## Global Constraints
- Copy: `Search your sources for "<words>"?`, buttons `All sources`, `Pinned sources`, and `Search all sources` when nothing is pinned.

## Review Focus
- A search of only filters (`is:finished`) shows no offer.
- No online source installed: no offer.
- Words in quotes and non-ASCII titles reach the sources as typed.

---

### Task 1: Plain words of a search

**Files:** Modify `src/search.rs` (function and its tests).

**Interfaces:** Produces `pub fn words(text: &str) -> String`.

- [ ] Test `plain_words_go_to_sources`:
  - `words("Solo Leveling") == "Solo Leveling"`
  - `words("genre:action is:finished") == ""`
  - `words("\"One Piece\" -is:read title:Naruto -x") == "One Piece Naruto"`
  - `words("Ore no: Kanojo") == "Ore no: Kanojo"` (not a field)
  - `words("進撃の巨人") == "進撃の巨人"`
- [ ] Run `cargo test --lib search::` → fails to compile / fails.
- [ ] Implement with `split`: skip negated words, skip known fields except `title`, drop the `title:` prefix, join parts and words with spaces.
- [ ] Run → passes. Commit.

### Task 2: The offer in the library

**Files:** Modify `src/ui/library.rs`, `src/ui/online.rs`. Test `tests/window.rs`.

**Interfaces:** Consumes `search::words`, `everywhere::offered`. Produces
`online::Page::search_everywhere(&mut self, words: &str, settings: &Settings)` that opens the search view.

- [ ] Test `an_empty_search_offers_the_sources` (window test, with the test `Site` source and a pinned source):
  type a title that is not in the library; the label `Search your sources for "…"?` shows; click
  `Pinned sources`; the search view shows (button `Search`/results of Some Site) and `settings.only_pinned` is true.
  Typing `is:finished` alone shows no offer.
- [ ] Run → fails.
- [ ] Implement the offer under the empty message and the "Similar ones" heading; buttons as in Global Constraints.
- [ ] Run → passes. Commit.

### Task 3: Check
- [ ] `cargo clippy --locked --release --all-targets -- -D warnings` → clean.
- [ ] `cargo test --locked --release --no-fail-fast` → all pass.
