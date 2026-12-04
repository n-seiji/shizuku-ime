---
paths:
  - "scripts/**"
  - "src/deps.rs"
  - "Cargo.toml"
  - "Cargo.lock"
  - ".github/**"
  - "tools/release-age-allow.txt"
---

# Packaging and dependencies

## Build

- `mise run app`: `output/Shizuku.app` + `Info.plist`, `resources/` (`resources/judge/` if any), `dictionary/`, `LICENSE`, `NOTICE`, `THIRD_PARTY_LICENSES`.
- `mise run judge-model` (before `app`): pinned MIT rinna model -> `resources/judge/model_q8_0.gguf`, `tokenizer.json` (`tools/gen_judge_model.py`; `HF_HUB_OFFLINE=1` uses only the local HF cache). 41MB, gitignored. Absent: engine order, `judge: not configured` once.
- `mise run install` / `uninstall`: `~/Library/Input Methods`; add in Input Sources to test.

## Distribution

Developer ID-signed, notarized `.pkg`: `scripts/stage-app.sh`, `scripts/sign-app.sh <identity|->`, `scripts/package-app.sh` (zip), `scripts/build-pkg.sh <installer identity|->` -> `dist/Shizuku-<version>.pkg`.
- User-home domain: no admin password.
- `-` = unsigned (`pkgutil --payload-files` / `--expand`). Never `installer` onto your real `~/Library/Input Methods`.
- Writes the bundle in place (empty component plist): a swap leaves Shizuku unusable until re-added in Input Sources; deleting drops it.
- postinstall removes unshipped files: they break the signature seal.
- `scripts/stage-app.sh` fails on a `dogfood` path.

## Dependency age

Nothing under 7 days old.
- `mise run release-age` (`scripts/check-release-age.sh`): `Cargo.lock` vs crates.io, fails closed, `MIN_AGE_DAYS`, cache `target/release-age-cache.tsv`.
- Exceptions: `name version # reason` in `tools/release-age-allow.txt`.
- uv `exclude-newer = "7 days"` (re-run `uv lock --script tools/gen_judge_model.py` after changing dependencies); `mise.toml` `minimum_release_age = "7d"`.
- `ci.yml` only, not `release.yml`: aging never blocks rebuilding a reviewed release.

## Dictionary location

- Order: `SHIZUKU_DICTIONARY` (an invalid value is an error, no silent fallback) -> `<exe>/../Resources/dictionary` (app bundle) -> the repo's `dictionary/`, in debug builds and tests only.
- Release binaries never fall back to the repo, so a missing bundle copy shows up in dev installs. The mise tasks set `SHIZUKU_DICTIONARY`.
- When it cannot be opened: logged once (NSLog), reopening retried at most every 5 minutes, conversion degrades to hiragana / katakana / raw candidates.

## Crates

`objc2`, `objc2-foundation`, `regex`, `unicode-segmentation`, `unicode-normalization`, `serde_json`, `rayon` (the judge). The GGUF reader (`src/gguf.rs`) and the tokenizer (`src/tokenizer.rs`) are in-tree, and the matmuls call Accelerate directly from `platform.rs`.
