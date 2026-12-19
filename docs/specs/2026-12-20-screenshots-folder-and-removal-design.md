# Screenshots from the folder, and removing single entries

Status: draft, 2026-12-20, builder-checked.

## Why

Two gaps showed up together. The only way to get rid of a clipboard entry
is Clear, which wipes all of them: a private copy, or test entries, can't
be removed on their own. And the Screenshots tab shows only the image
entries of the clipboard history, which holds 200 entries, while the
owner's Windows Screenshots folder holds 854 snips (198 MB) that Mullion
never shows. Mullion's own full-screen captures go to a third place,
`Pictures\Mullion Captures`.

The owner wants every screenshot in one place they can use however they
like, with Mullion as a view onto it, and deleting something in Mullion
to delete it, files included, as anyone would expect.

Success: the Screenshots tab shows every screenshot in the Screenshots
folder, newest first, Snipping Tool's and Mullion's alike. Any clipboard
entry or screenshot can be removed with one visible click, and a removed
screenshot's files in the listed folders are gone (to the Recycle Bin).

## Goals

- The Screenshots tab lists the images in Windows' Screenshots folder.
- Mullion's full-screen captures are saved to that same folder, and the
  existing captures move there once.
- New screenshots appear without reopening the panel.
- Remove one clipboard entry, from the Clipboard tab or quick paste.
- Remove one screenshot from the Screenshots tab.
- Removing a screenshot, or an image entry in the clipboard, also sends
  every saved file of that picture to the Recycle Bin, and drops the
  matching entry from the other list.

## Non-goals

- Importing the folder into the clipboard history. The history keeps its
  200-entry cap and its own store; nothing is copied twice.
- Folders other than the Screenshots folder (and the capture setting's
  override, below): no Downloads, no Game Bar `Videos\Captures`.
- Undo inside Mullion. The Recycle Bin is the undo for files; a removed
  text entry is gone, as with Clear today.
- Renaming, moving or editing screenshots.
- Multi-select or bulk delete beyond the existing Clear.

## Anti-goals

- Deleting a file that isn't the same picture. A file is only removed on
  an exact pixel match (below), never on name or time alone.
- Deleting permanently. Every file removal goes to the Recycle Bin.
- A confirmation dialog on every removal: one click, like Clear.
- Decoding hundreds of full-size images, or holding hundreds of
  thumbnails in memory, just to show the tab.

## Constraints

- Win32 / Rust / Slint, cross-built from WSL like the rest of Mullion.
  Modules stay independent: core wires one module to another.
- The Screenshots folder is the known folder `FOLDERID_Screenshots`
  (`{b7bede81-df94-4682-a7d8-57a52620b86f}`), which the user can move;
  never hardcode `Pictures\Screenshots`.
- Snipping Tool writes a snip's file a moment after the snip lands on the
  clipboard, so the two arrive separately and in either order.
- Clipboard image entries already carry `image_codec::pixel_hash` of
  their pixels (`EntryKind::Image { hash, .. }`), and every entry has
  `copied_at`. That hash is the link between an entry and a file.
- Verified on the owner's machine (2026-12-20): all 11 Snipping Tool
  files saved in the previous two days hash exactly like their clipboard
  entries (the hash leaves alpha out, so DIB and PNG agree). All 853
  files in the folder are PNG.
- The clipboard's listener thread owns the store's disk writes (Clear is
  posted to it as `WM_MULLION_CLEAR` for that reason); single removals
  must go the same way.

## Approaches

**A. The tab is a view of the folder (chosen).** The Screenshots tab
lists the folder's files; Mullion's captures save into it; clipboard
images stay in the Clipboard tab. Every screenshot is in one place with
no cap and no second copy. Cost: image copies that aren't screenshots (a
picture copied from a web page) leave the Screenshots tab; they remain in
the Clipboard tab.

**B. Import the folder into the clipboard history.** Rejected: the
history's 200-entry cap, and every screenshot stored twice (another
198 MB).

**C. Keep the clipboard grid and add an "older" section from the
folder.** Rejected: two lists of the same thing in one tab, and no answer
to which one a snip is in.

The owner picked A, with the folders merged.

## Decided by the owner

- The Screenshots tab is the folder view (A).
- Mullion's captures go into Windows' Screenshots folder; the separate
  Mullion folder goes away.
- Removing a screenshot or an image entry removes its files too, both
  Mullion's captures and Snipping Tool's saved snips, to the Recycle Bin.
- Removal is a visible ✕, not a right-click menu (people don't
  right-click, as with Keep awake).

## Design

### Where screenshots live

- `capture`'s default output folder becomes the Screenshots known folder.
  `Settings.output_dir` stays as an override; `None` now means the known
  folder.
- Merge, once: when `output_dir` is `None` and `Pictures\Mullion Captures`
  exists, move its `mullion-capture-*.png` files into the Screenshots
  folder (skipping a name that already exists there), then remove the old
  folder if it's empty. Runs when `capture` starts; costs nothing after
  the folder is gone.
- The tab lists the Screenshots folder, plus `output_dir` when it is set
  and is a different folder.

### The Screenshots tab

```
[ Snip area  Win+Shift+S ] [ Full screen  Ctrl+… ]
Screenshots · 854                         [Open folder]
┌──────────┐┌──────────┐
│        ✕ ││          │   ✕ shows on hover, top right
│  thumb   ││  thumb   │   age pill bottom left, as today
└──────────┘└──────────┘
        …
         [ Show more ]
```

- Files with `.png`, `.jpg` or `.jpeg`, newest first by modified time.
- The newest 60 show at first; "Show more" adds 60 at a time. Only the
  shown tiles' thumbnails are decoded and held.
- Thumbnails are made on a background thread (fit a 320 px box, like the
  clipboard's), cached on disk under
  `%LOCALAPPDATA%\mullion\screenshot-thumbs\`, keyed by path, size and
  modified time, so each file is decoded once ever. A tile shows an empty
  card until its thumbnail is ready.
- The same pass records each file's `pixel_hash` in a small index next to
  the thumbnails, so finding a file by picture never needs a decode.
- Click a tile: decode the file and put it on the clipboard (the
  clipboard listener records it as a history entry, as with any copy).
  The tile shows "Copied" as today.
- The listing refreshes when the panel opens and every 2 s while the
  Screenshots tab is on screen; nothing polls while the panel is hidden.
- "Open folder" opens the Screenshots folder in Explorer.
- The tab shows when `capture` is running. `clipboard` being off only
  means copies made from the tab aren't recorded in a history.

### Removing

| Where | Control | Removes |
|---|---|---|
| Clipboard tab, a text row | ✕ on hover | the entry |
| Clipboard tab, an image row | ✕ on hover | the entry, and every screenshot file with the same `pixel_hash` |
| Quick paste | Delete key on the highlighted row | as the Clipboard tab |
| Screenshots tab | ✕ on hover | the file, and every clipboard entry with the same `pixel_hash` |

- A clipboard removal is posted to the listener thread (a new
  `WM_MULLION_REMOVE` carrying the id), which drops the entry, saves the
  index and deletes the entry's `<id>.png` and `<id>.thumb.png`, the same
  path Clear takes for one entry.
- Files go to the Recycle Bin with `SHFileOperationW(FO_DELETE)` and
  `FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI`.
- Matching by picture uses the thumbnail index's hashes. A file the
  index hasn't reached yet is decoded and hashed on the spot, but only
  files modified within 2 minutes of the entry's copy time, so a removal
  never decodes the whole folder.
- A file that can't be recycled (open elsewhere, gone already) is left
  alone and logged; the rest of the removal still happens.
- After a removal both lists rebuild at once rather than on the next
  timer tick, so the row disappears under the click.

### Who does what

- `clipboard`: `remove(id)` (posts to the listener; returns the image's
  `pixel_hash` when it was an image) and `remove_matching(hash)`.
- `capture`: the folder listing, thumbnails and their index, the merge,
  `recycle(path)` returning the file's hash, and
  `recycle_matching(hash, copied_at)`.
- core: the tab and row callbacks, and the cross-module step (removing in
  one list, then calling the other module's matching removal).

### Edge cases (settled after the builder check)

These are the author's calls, not the owner's; flag any that look wrong.

- **JPEG files** list and can be removed from the tab, but never match a
  clipboard entry: a lossy decode can't equal the copied pixels. Snipping
  Tool saves PNG by default; the owner's folder is all PNG.
- **Identical pictures in several files** (two snips of an unchanged
  screen) are the same picture, so a removal recycles all of them. The
  Recycle Bin keeps that recoverable.
- **An image copied from elsewhere** that matches a file in the listed
  folders is that screenshot, so removing the entry recycles the file.
  An image matching no file just loses its entry.
- **`clipboard` off:** removing a screenshot skips the clipboard half;
  clicking a tile still puts the image on the clipboard.
- **Folder missing or unavailable:** ask for the known folder with
  `KF_FLAG_CREATE`. If that fails (a disconnected drive), fall back to
  `Pictures\Mullion Captures` for saving and list that, so a capture is
  never lost.
- **Merge collisions:** a file whose name already exists in the
  Screenshots folder gets ` (2)`, ` (3)`… before `.png`, so the old folder
  always empties and is removed. A move across drives (a redirected
  Pictures) is a copy then delete. The merge only runs when `output_dir`
  is unset.
- **Lookups:** `remove_matching(hash)` scans the at most 200 entries;
  no index needed. `clipboard::image_codec::pixel_hash` is already
  public and `capture` already depends on `clipboard`, so `capture`
  hashes files with it directly; core still does the cross-module
  removals.
- **Quick paste after Delete:** the list rebuilds in place and the
  highlight moves to the row that took the removed row's place (the one
  above, if it was the last).

## Left to the builder

- The thumbnail index's file format, and how it prunes entries for files
  that no longer exist.
- Exactly how the listing is diffed so tiles under the pointer don't jump
  on a refresh (the existing `sync_ordered_rows` is the pattern).
- The ✕ button's exact look; it should match the panel's `IconButton`
  and the existing `close` icon.
- Tests: the pure parts (merge's file selection, the 2-minute window,
  name and extension filtering, the index round trip) get unit tests in
  the existing style; the Win32 calls stay behind `cfg(windows)`.
