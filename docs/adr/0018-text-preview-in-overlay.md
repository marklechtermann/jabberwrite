---
status: accepted
date: 2026-12-28
---

# 0018: Text preview above the recording badge

## Context

Finished parts are recognized while recording (ADR 0017), so their text can be shown before it is pasted.

## Decision

- The overlay shows the last three lines of the text above the badge, white on a translucent dark box. It disappears with the badge.
- The text appears part by part. The part being spoken is not recognized in advance, because that would recognize the same audio several times.
- The overlay window always has the size for the text and is transparent where nothing is drawn. Clicks still pass through. Resizing it for every text would be harder to get right on three platforms.
- On Wayland the text is drawn with pango and cairo, which GTK already brings, on the same layer-shell surface as the badge (ADR 0008).
- `show_preview` turns it off (Settings → General); it is on by default.

## Consequences

- The dictation is visible to others while the screen is shared.
- GNOME on Wayland has no badge and therefore no preview.
- On X11 without a compositing manager the unused window area is not transparent, as before, but it is larger now.
