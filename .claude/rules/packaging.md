---
paths:
  - "scripts/**"
  - "Cargo.toml"
  - "Cargo.lock"
  - ".github/**"
  - "tools/release-age-allow.txt"
---

# Packaging and dependencies

## Build and install

- `mise run app` - Build the release binary and package `output/Shizuku.app` (copies `Info.plist`, `resources/` including `resources/judge/` if present, `dictionary/`, `LICENSE`, `NOTICE`, `THIRD_PARTY_LICENSES`)
- `mise run judge-model` - Download rinna/japanese-gpt2-xsmall (MIT, pinned revision) from Hugging Face and write `resources/judge/model_q8_0.gguf` + `tokenizer.json` with `tools/gen_judge_model.py` (uv script; set `HF_HUB_OFFLINE=1` to use only the local HF cache). The files are 41MB, gitignored and never committed. Run it before `mise run app`; without them the app still works on the engine's order and logs `judge: not configured` once
- `mise run install` / `mise run uninstall` - Copy to / remove from `~/Library/Input Methods`
- Manual testing of the IME itself needs the app installed in `~/Library/Input Methods` and added in System Settings > Keyboard > Input Sources.

## Distribution

Distribution is a Developer ID-signed, notarized `.pkg` (no Homebrew cask): `scripts/stage-app.sh`, `scripts/sign-app.sh <identity|->`, `scripts/package-app.sh` (secondary zip), then `scripts/build-pkg.sh <installer identity|->` writes `dist/Shizuku-<version>.pkg` (current-user-home domain only, so no admin password). `-` leaves it unsigned for local checks (`pkgutil --payload-files`, `pkgutil --expand`); never run `installer` against your real `~/Library/Input Methods` to test. The pkg writes into an existing bundle in place (an empty component plist, so no bundle handling), because the default whole-bundle swap leaves Shizuku unusable until it is removed and added again in Input Sources; its postinstall removes files the new version no longer ships, which would break the code signature seal. Deleting the bundle first drops it from Input Sources

## Dependency age

Versions published less than 7 days ago must not be used (like pnpm's `minimumReleaseAge`). `mise run release-age` (`scripts/check-release-age.sh`) checks every crates.io package in `Cargo.lock` against the crates.io API (fails closed; `MIN_AGE_DAYS` overrides; results cached in `target/release-age-cache.tsv`). Emergency exceptions: a line `name version # reason` in `tools/release-age-allow.txt`. uv uses `exclude-newer = "7 days"` in `tools/gen_judge_model.py` (re-run `uv lock --script tools/gen_judge_model.py` after changing dependencies), and `mise.toml` sets `minimum_release_age = "7d"`. CI runs the check in `ci.yml` only, not in `release.yml`, so a dependency aging past 7 days never blocks rebuilding an already-reviewed release.
