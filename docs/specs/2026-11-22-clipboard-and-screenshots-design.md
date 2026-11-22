# Clipboard history with images, and a Screenshots tab

Status: draft, 2026-11-22, builder-checked. Follow-up (separate spec): B, a quick-paste hotkey popup.

## Why

The owner copies a lot, then picks an earlier copy to paste, often into a
Claude Code terminal: text, and screenshots taken with Win+Shift+S. Today
they can't get an old snip back easily, can't search old copies, and lose
everything on restart. Mullion's clipboard keeps the last 50 *text* copies
in memory only, and its Capture tab grabs the whole primary monitor to a
PNG that is never put on the clipboard.

Success: any text or image copied in the last few days can be found in a
couple of seconds (scroll or search) and is back on the clipboard with one
click, ready for Ctrl+V in the terminal.

## Goals

- Record every clipboard change that carries text or an image, including
  Win+Shift+S snips and Mullion's own captures.
- Keep the history on disk, so it survives a restart and a reboot.
- Search the text entries.
- Show image entries as thumbnails.
- One click puts any entry back on the clipboard, text or image.
- A Screenshots tab: the recent image entries as a thumbnail grid, a
  button that opens Windows' own snip overlay, and full-screen capture.

## Non-goals

- Our own region-selection overlay. Win+Shift+S already does it well, and
  its snips flow into the history.
- Pasting into the previous app (that is B), pinning, OCR or searching
  images, files (CF_HDROP), rich text or HTML. Plain text only.
- Syncing across machines.

## Anti-goals

- **A secret ending up on disk.** Copies a password manager marks as
  private must never be stored, in memory or on disk.
- Blocking the UI thread on disk or image work, or the panel stuttering as
  the history grows.
- A history folder that grows without bound.

## Approaches considered

- **A, one history for text and images (chosen).** Extend the existing
  listener and history; the Screenshots tab is a view of the image entries.
- **B, A plus a quick-paste hotkey popup.** Chosen as the follow-up, once A
  is in use.
- **C, our own region capture.** Rejected: duplicates Win+Shift+S, which
  the owner already likes.

## Design

### What gets recorded

On each `WM_CLIPBOARDUPDATE` (existing listener thread):

1. **Skip private copies.** If the clipboard holds any of these registered
   formats, record nothing: `ExcludeClipboardContentFromMonitorProcessing`,
   `Clipboard Viewer Ignore`, or `CanIncludeInClipboardHistory` with a
   DWORD value of 0. These are the flags Windows' own clipboard history
   honours, and password managers set them.
2. **Image** if the clipboard has `CF_DIBV5` or `CF_DIB`: decode to RGBA.
   Win+Shift+S puts a DIB there.
3. **Text** otherwise, from `CF_UNICODETEXT` (as today).

If a copy carries both, the image wins (e.g. copying an image from a
browser), because that's the part that's hard to get back.

Duplicates move to the top instead of being added again. Text matches by
exact string. Images match by a hash of their RGB pixels, ignoring alpha,
so a DIB without alpha and a DIBV5 or PNG with it count as the same
picture.

### Storage

`%LOCALAPPDATA%\mullion\clipboard\`. This is local, not roaming, because
images are large.

- `history.toml`: the index, newest first. Each entry has an id, a kind
  (text or image), a copied-at time and, for text, the text itself.
  Written to a temp file and renamed into place after each change, on the
  listener thread.
- `<id>.png`: the full image. `<id>.thumb.png`: at most 320 px wide, for
  the UI.
- The capacity setting (`clipboard.capacity`) rises from 50 to 200, with
  text and images in one list. A stored value of exactly 50 (the old
  default, which saved configs carry) is read as 200. When an entry is
  evicted, its PNGs are deleted.
- **No age limit (owner's decision).** Entries stay until 200 newer ones
  push them out or the owner clears the history. The owner accepts that
  unflagged copies, such as a password copied from a browser or terminal,
  are kept in plain text in the index until then.
- Image files are also capped at 500 MB in total. Past that, the oldest
  image entries are evicted first. *(My call: 200 full-size 4K snips could
  reach well over 1 GB.)* Text is stored inline in the index whatever its
  size; the rewrite happens on the listener thread, never the UI's.
- "Clear history" empties the index and deletes every PNG.
- At start, load the index and drop entries whose PNG is missing. A
  corrupt index is renamed `history.toml.bad` and history starts empty; it
  is never a startup failure.

### Copying back

- Text: as today (`CF_UNICODETEXT`).
- Image: load `<id>.png` and set both `CF_DIB` and the registered `PNG`
  format, so terminals, browsers and Office all accept it.

Copying back raises our own clipboard update. The copy-back records the
clipboard sequence number it produced (`GetClipboardSequenceNumber`). When
the listener sees that number, it moves that entry to the top by id,
without re-reading or re-decoding anything. Recently used is near the top.

### Panel: Clipboard tab

The tab becomes the full history, and the separate "Clipboard history"
window goes away, along with its only entry point (the tab's "Open
history" button). *(My call: two surfaces showing the same list doubles
the UI work, and B adds a second surface later.)*

- A search field at the top filters text entries, case-insensitive
  substring. While a search is active, image entries are hidden.
- Below it, the entries newest first, in the panel's existing scroll:
  - Text row: up to two lines of preview, plus a relative time ("2m ago").
  - Image row: the thumbnail (about 64 px tall, aspect kept), its size
    (e.g. "1280×720"), and the time.
- Clicking a row copies it, and the row briefly shows "Copied".
- A "Clear" action sits in the section header.
- Empty state: "Copy something and it shows up here." With no matches:
  "No copies match".

### Panel: Screenshots tab (was Capture)

- Two buttons side by side:
  - **Snip area** opens Windows' snip overlay (the `ms-screenclip:` URI,
    the same overlay as Win+Shift+S).
  - **Full screen** is the existing capture, keeping its hotkey and its
    names (`capture` module, `capture.screen` hotkey). It now also puts the
    capture on the clipboard, through a `set_image` helper the clipboard
    crate exports (capture depends on the clipboard crate as a library).
    The listener then records it like any other copy, with its own PNG.
- Below them, a two-column grid of the image entries, newest first.
  Clicking a thumbnail copies the image.
- Empty state: "Snips you take show up here."
- Full-screen captures are still saved to `Pictures\Mullion Captures`, as
  today.

### Threads and refresh

The panel picks up new entries on its existing refresh timer, which also
keeps the "2m ago" labels current. The history carries a change counter,
and the panel rebuilds its rows only when that counter moves.

Clipboard reading, decoding, hashing, PNG encoding and disk writes all
happen on the listener thread. The UI thread only reads the in-memory
index and loads thumbnails by path. Copying an image back reads and
encodes off the UI thread.

## Constraints

- Windows 10 1809+ (as the app today). Rust, Slint 1.17, existing crates.
  `image` (png only) moves into the clipboard module. No new crates
  without a ledgered reason.
- The gates as for the rest of the repo: clippy clean, Windows and host
  tests.
- The privacy filter and the deletion paths are a risk surface. They get
  a reviewer before merge to main.

## Left to the builder

- The exact index schema, and the id scheme (time-based is fine).
- Which hash to use for image identity.
- How the "Copied" feedback times out.
- How large text is previewed. Text is stored whole.
