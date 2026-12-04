---
paths:
  - "src/imk.rs"
  - "src/imk_client.rs"
  - "src/platform.rs"
  - "src/input.rs"
  - "src/controller.rs"
---

# IMK controller and platform glue

## `src/imk.rs`

`src/imk.rs` - `ShizukuInputController` (IMKInputController subclass). Turns IMK callbacks into `Session` calls and executes the returned `Effect`s. Holds the per-controller state. While a composition is open the host's marked text follows its cursor, so anything that moves the cursor commits first (`Controller::commit_if_composing`, the same path as `commitComposition:`): a Cmd / Ctrl / Option shortcut that is not a translit key (`Route::PassThrough`, e.g. Ctrl+P, Cmd+V, and Option+key; the shortcut is still passed to the host, so it acts after the commit, and the context is kept) and a left mouse down, which includes a click inside the marked text itself. `input::route_while(input, composing)` is the routing both `handleEvent:` and the simulator use: while something is composing, Ctrl+H is Backspace and Ctrl+M is Enter (identified by `characters_ignoring_modifiers`; with nothing composing they stay `PassThrough`), so the host never deletes a committed char or inserts a newline after a commit. The mouse down is handled on two paths that both call `Controller::on_mouse_down` (the second call is a no-op because nothing is composing any more): `handleEvent:client:` (IMK most likely delivers `NSLeftMouseDown` there because the class implements it; `platform::is_left_mouse_down`, answered NO so the host handles the click) and `mouseDownOnCharacterIndex:coordinate:withModifier:continueTracking:client:` (also NO). `recognizedEvents:` includes `NSEventMaskLeftMouseDown` so IMK delivers the event, which also turns off IMK's own commit-on-click, hence the explicit commit. Each path writes a `mouseDown path=handleEvent|imk composing=0|1` trace line (no text) so a real-device check can tell which fired. Arrow / Home / End style keys (`Route::Navigation`) are swallowed while something is pending, so they never move the cursor.

Not done: a guard that treats the next key as commitComposition when the host reports no marked range (`markedRange` = NSNotFound) while we think we have one, because some hosts report NSNotFound for valid marked text and a wrong guess would commit mid-composition.

## `src/platform.rs`

`src/platform.rs` - Cocoa / InputMethodKit / libdispatch glue via `objc2` (NSLog, main-queue dispatch wrapped in `catch_unwind`, candidate panel, defaults, secure-input check). Keep new `unsafe` here (it also holds the Accelerate `cblas_sgemm` (`sgemm_abt`) and NEON `q8_dot_rows` code the judge calls, plus the QoS / App Nap calls); `src/imk_client.rs` (host app text client) and the Objective-C class declaration in `src/imk.rs` are the only other places with it. `src/judge.rs` is `#![forbid(unsafe_code)]`. All other modules are `#![forbid(unsafe_code)]` or have none.
