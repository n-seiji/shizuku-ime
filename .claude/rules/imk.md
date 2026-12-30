---
paths:
  - "src/imk.rs"
  - "src/imk_client.rs"
  - "src/platform.rs"
  - "src/input.rs"
  - "src/trace.rs"
  - "src/main.rs"
  - "src/menu.rs"
  - "src/controller.rs"
  - "src/controller/**"
---

# IMK controller and platform glue

`src/imk.rs`: `ShizukuInputController` turns IMK callbacks into `Session` calls and runs `Effect`s.

## Commit before the cursor moves

Both `handleEvent:client:` and the simulator send every key to `Controller::on_key_event`. Returning early for shortcuts in IMK skips the commit.

Marked text follows the host cursor, so these commit first (`Controller::commit_if_composing`, as `commitComposition:`):
- Non-translit Cmd / Ctrl / Option (`Route::PassThrough`: Ctrl+N, Ctrl+P, Cmd+V); passed on after, context kept.
- Left mouse down, inside the marked text too.
- `Route::Navigation` keys are swallowed while pending.
- `input::route_while(input, composing)` (`handleEvent:`, simulator): composing, Ctrl+H = Backspace, Ctrl+M = Enter (`characters_ignoring_modifiers`), so the host never deletes or adds a newline after a commit; idle: `PassThrough`.

## Text before the caret

`Client::preceding_text` normally reads up to 100 UTF-16 units before the insertion point via IMKTextInput's `selectedRange` and `attributedSubstringFromRange:`. If a single ASCII token fills that window, one additional substring request within the same deadline can bring the total to 512 UTF-16 units. Keep the extra text only for a confirmed trailing link. A caret at the start returns an empty string. A selection, unsupported access, an exception, or a different returned length gives `None`. The IMK bridge never logs or saves the text. Cursor and substring requests share an 8 ms deadline. In-flight synchronous calls cannot be interrupted. Skip further requests after the deadline, discard late replies, and suppress reads for one second on that controller.

## Mouse down

- Which path IMK uses is not known: it most likely delivers `NSLeftMouseDown` to `handleEvent:client:` because the class implements it. So both paths are handled.
- `handleEvent:client:` (`NSLeftMouseDown`, `platform::is_left_mouse_down`) and `mouseDownOnCharacterIndex:coordinate:withModifier:continueTracking:client:` both call `Controller::on_mouse_down` (the second call is a no-op) and answer NO, so the host handles the click.
- `recognizedEvents:` has `NSEventMaskLeftMouseDown` to get it; that ends IMK's commit-on-click, hence ours.
- Each path writes a trace line `mouseDown path=handleEvent|imk composing=0|1` (no text), so a real-device check can tell which fired.

Not done: commit on the next key when `markedRange` = NSNotFound mid-composition. Some hosts report it for valid marked text; a wrong guess commits mid-composition.

## Unsafe

New `unsafe` goes in `src/platform.rs`; `src/imk.rs` has it only for the Objective-C class declaration (`src/imk_client.rs` is the other place). Enforced by `deny(unsafe_code)` in `src/main.rs`.

## Input menu

`src/menu.rs` lists the items (no Cocoa, unit-tested); `imk.rs` maps each action to a selector and `platform::build_menu` builds the `NSMenu`. In order:
- the live-conversion toggle (`toggleConversionMode:`);
- `Shizuku <version>` (`CARGO_PKG_VERSION`), no action, so macOS shows it disabled;
- `最新版をダウンロード…` (`openDownload:`): `platform::open_url` asks macOS (`NSWorkspace openURL:`) to open `menu::DOWNLOAD_URL`, the latest release page with the versioned package link, in the default browser. The browser downloads it; the IME never does (no `NSURLSession`, no network crate; `scripts/check-no-network.sh` guards this). It does not touch a composition in progress. Trace line `openDownload id=N ok=0|1`.

## Process-wide settings

- Live conversion is one setting, `ShizukuLiveConversionEnabled`. Unset = on (`LIVE_CONVERSION_DEFAULT` in `src/imk.rs`); a value stored by the menu toggle, off included, wins. Every controller follows it on its next key or menu open. The simulator still starts in Space mode (`<live>` switches), so the oracles do not change.
- Key-event trace: `defaults write dev.n-seiji.inputmethod.Shizuku ShizukuTrace -bool true` (`src/trace.rs`). It never records typed text.
- `src/main.rs` dispatches the dev-tool flags, otherwise starts the IME.
