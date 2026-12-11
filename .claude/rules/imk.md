---
paths:
  - "src/imk.rs"
  - "src/imk_client.rs"
  - "src/platform.rs"
  - "src/input.rs"
  - "src/trace.rs"
  - "src/main.rs"
  - "src/controller.rs"
---

# IMK controller and platform glue

`src/imk.rs`: `ShizukuInputController` turns IMK callbacks into `Session` calls and runs `Effect`s.

## Commit before the cursor moves

Marked text follows the host cursor, so these commit first (`Controller::commit_if_composing`, as `commitComposition:`):
- Non-translit Cmd / Ctrl / Option (`Route::PassThrough`: Ctrl+P, Cmd+V); passed on after, context kept.
- Left mouse down, inside the marked text too.
- `Route::Navigation` keys are swallowed while pending.
- `input::route_while(input, composing)` (`handleEvent:`, simulator): composing, Ctrl+H = Backspace, Ctrl+M = Enter (`characters_ignoring_modifiers`), so the host never deletes or adds a newline after a commit; idle: `PassThrough`.

## Mouse down

- Which path IMK uses is not known: it most likely delivers `NSLeftMouseDown` to `handleEvent:client:` because the class implements it. So both paths are handled.
- `handleEvent:client:` (`NSLeftMouseDown`, `platform::is_left_mouse_down`) and `mouseDownOnCharacterIndex:coordinate:withModifier:continueTracking:client:` both call `Controller::on_mouse_down` (the second call is a no-op) and answer NO, so the host handles the click.
- `recognizedEvents:` has `NSEventMaskLeftMouseDown` to get it; that ends IMK's commit-on-click, hence ours.
- Each path writes a trace line `mouseDown path=handleEvent|imk composing=0|1` (no text), so a real-device check can tell which fired.

Not done: commit on the next key when `markedRange` = NSNotFound mid-composition. Some hosts report it for valid marked text; a wrong guess commits mid-composition.

## Host text

`TextClient::text_before_cursor(max_chars)` (`imk_client.rs`; when it is called: `context.md`) uses two `IMKTextInput` selectors, `selectedRange` and `attributedSubstringFromRange:` (then `string` on the result), each through `catch_objc`. Checked against `IMKInputSession.h` (HIToolbox, macOS SDK).
- `selectedRange` is `NSNotFound` when the host lacks TSMDocumentAccess: `None`. With a selection, the end is the selection start. Location 0 is `Some("")` with no second call. `markedRange` is not called (extra round trip; no mark of ours exists at composition start).
- Asks for `2 * max_chars` UTF-16 units (a char is at most 2) and keeps the last `max_chars` chars. A range that cuts a surrogate pair can return more or fewer units (the header says so): a leading U+FFFD is dropped.
- nil, exception, an empty answer for a range that was not empty, or an answer whose UTF-16 length is 2 or more units off the requested length: `None` (a host that ignores the range and returns the selection or the whole document must not feed text after the cursor; 1 unit off is a split pair and is accepted). Only location 0 is a genuinely empty line, and the controller keeps the store for an empty line anyway (`context.md`).
- Not measured on a real host yet: latency per call, and which hosts answer. The trace line `host-context` has the ms.

## Unsafe

`src/platform.rs`: `objc2` glue (NSLog, `catch_unwind` dispatch, panel, defaults, secure input), `cblas_sgemm` (`sgemm_abt`), `q8_dot_rows`, QoS / App Nap. Keep new `unsafe` here. `src/imk_client.rs` and the Objective-C class declaration in `src/imk.rs` are the only other places with it. Rest (`src/judge.rs` too): `#![forbid(unsafe_code)]` or none.

## Process-wide settings

- Live conversion is one setting, `ShizukuLiveConversionEnabled` (default off = Space). Every controller follows it on its next key or menu open.
- Key-event trace: `defaults write dev.n-seiji.inputmethod.Shizuku ShizukuTrace -bool true` (`src/trace.rs`). It never records typed text.
- `src/main.rs` dispatches the dev-tool flags, otherwise starts the IME.
