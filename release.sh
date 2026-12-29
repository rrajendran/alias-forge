#!/bin/bash
# Usage: ./release.sh <version>
# Builds on THIS machine and uploads to a DRAFT release. Never publishes.
# Publish by hand once every platform's installer is attached and tested.
set -e
GREEN='\033[0;32m'; RED='\033[0;31m'; NC='\033[0m'
REPO=rrajendran/alias-forge

[ -n "$1" ] || { echo -e "${RED}Usage: ./release.sh <version>${NC}"; exit 1; }
[ "$(git branch --show-current)" = "main" ] || { echo -e "${RED}Release only from main${NC}"; exit 1; }
git diff-index --quiet HEAD -- || { echo -e "${RED}Uncommitted changes${NC}"; exit 1; }

npm version "$1" --no-git-tag-version --allow-same-version >/dev/null
v=$(node -p "require('./package.json').version")
sed -i.bak -E "0,/^version = \".*\"/s//version = \"${v}\"/" src-tauri/Cargo.toml && rm -f src-tauri/Cargo.toml.bak
sed -i.bak -E "s/\"version\": \"[^\"]+\"/\"version\": \"${v}\"/" src-tauri/tauri.conf.json && rm -f src-tauri/tauri.conf.json.bak

if git rev-parse "v$v" >/dev/null 2>&1 || gh release view "v$v" --repo $REPO >/dev/null 2>&1; then
  echo -e "${RED}v$v already exists (tag or release). Not touching it.${NC}"; exit 1
fi

(cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings)
git add package.json src-tauri/Cargo.toml src-tauri/tauri.conf.json
git diff --cached --quiet || git commit -m "AliasForge Release - v${v}"
git tag "v$v"
git push origin main "v$v"

gh release create "v$v" --draft --title "Release - v$v" --notes-file releaseNote.md --repo $REPO
(cd src-tauri && cargo tauri build)
find src-tauri/target/release/bundle -type f \( -name '*.dmg' -o -name '*-setup.exe' -o -name '*.AppImage' -o -name '*.deb' \) \
  -exec gh release upload "v$v" {} --repo $REPO --clobber \;
echo -e "${GREEN}Draft v$v ready. Publish manually after testing.${NC}"
