# Search your sources when the library has nothing

## Why
When a search in the library's main search bar finds nothing, the series is probably not in the
library yet. The user should be able to look for it in their online sources from there, without
typing it again.

## What the user gets
- Under "Nothing fits your search." a line reads *Search your sources for "Solo Leveling"?*, with
  two buttons: **All sources** and **Pinned sources**.
- A click opens the existing search in many sources (Online sources, "Search all sources") with
  those words and that scope. The scope is remembered, as that page's own switch does.
- It also shows under "Nothing exactly like that. Similar ones": near misses may not be what was
  meant (builder's call, stated to the user).
- **Pinned sources** shows only if a pinned source exists; otherwise one button,
  **Search all sources**.
- Not shown when no online source is installed, or when the search holds no plain words.

## Constraints
- Library searches can hold filters (`genre:action`, `is:finished`, `-word`). Sources do not know
  them. Only plain words go to the sources: unfielded words and `title:` words, without negated
  ones, with quotes taken off.

## Approaches
1. Reuse the existing search in many sources (`src/ui/everywhere.rs`), opened from the library
   with the words and the scope. **Chosen**: it is already built, with its All/Pinned switch.
2. A new results list inside the library. Rejected: it would duplicate that page.

## Non-goals
- No search filters for sources. No search on every keystroke: only on a click.
