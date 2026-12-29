# AliasForge 2.0.0

**Shape your shortcuts once, use them everywhere.**

AliasForge is now a native Rust app (Tauri). It is smaller, starts faster and uses less memory. Your aliases, profiles and settings carry over unchanged.

## What's new
- Automatically finds installed shells (zsh, bash, fish) and lets you pick one
- Disabled aliases are now removed from your shell when you save
- Small splash screen on start-up
- Same safe export: backup before every write, only the AliasForge block is touched, one-click rollback

## Upgrading from 1.x
Download the installer for your system below and install over the old app. Your data in the AliasForge data folder is kept. Back up first with Export if you like.

## Notes
- macOS and Windows builds are not code-signed yet; your system may ask you to confirm opening them.
- Windows 32-bit (ia32) is no longer built.
