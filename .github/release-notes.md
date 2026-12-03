<!--
  Release notes template, used for every release by .github/workflows/release.yml.
  Placeholders replaced automatically:
    {{TAG}}      the pushed tag, e.g. v0.2.0
    {{VERSION}}  the version without "v", e.g. 0.2.0 (from src-tauri/tauri.conf.json)
  Installer file names follow this pattern:
    macOS Apple Silicon  quick_<version>_aarch64.dmg
    macOS Intel          quick_<version>_x64.dmg
    Windows              quick_<version>_x64_en-US.msi  /  quick_<version>_x64-setup.exe
  Edit the draft release on GitHub to add "What's new" before publishing.
-->
## quick {{TAG}}

### macOS — read this first

macOS may say **"quick" is damaged and can't be opened**. The file is **not** corrupted. This is Gatekeeper blocking a downloaded app that isn't notarized by Apple: quick is a free, unsigned app. It's only *ad-hoc* signed, not signed with a paid Apple Developer certificate. Clearing the download quarantine fixes it.

**Easiest — one command (clean reinstall):** paste this into **Terminal**. It quits quick, deletes earlier copies (the app and old `quick_*.dmg` downloads), downloads the newest release for your Mac, clears the quarantine, installs and opens it. Your settings and saved API key are kept.

```
curl -fsSL https://github.com/kiszafir/quick/releases/latest/download/install-quick-macos.sh | bash
```

To only remove quick: add ` -s -- --uninstall` after `bash`.

**Already downloaded the `.dmg`? — karantén-feloldó szkript:** download **`fix-quarantine-macos.sh`** from the assets below, next to the `.dmg`, then run in **Terminal**:

```
bash ~/Downloads/fix-quarantine-macos.sh
```

It finds the right `.dmg` for your Mac in Downloads, clears the quarantine, installs quick into Applications, clears the app's quarantine and opens it. If quick is already in Applications, `bash ~/Downloads/fix-quarantine-macos.sh --app-only` only clears the app.

**Or by hand:**

**1. Before opening the disk image**, clear the quarantine on the download and open it:

Apple Silicon (M1/M2/M3/M4…):

```
xattr -d com.apple.quarantine ~/Downloads/quick_{{VERSION}}_aarch64.dmg
open ~/Downloads/quick_{{VERSION}}_aarch64.dmg
```

Intel Mac: use the `x64` file instead:

```
xattr -d com.apple.quarantine ~/Downloads/quick_{{VERSION}}_x64.dmg
open ~/Downloads/quick_{{VERSION}}_x64.dmg
```

**2.** Drag **quick** into **Applications**.

**3. After dragging it to Applications**, clear the quarantine on the app itself:

```
xattr -dr com.apple.quarantine /Applications/quick.app
```

Then start quick from Applications. It runs in the menu bar. On first use, allow it under **System Settings → Privacy & Security → Accessibility** so it can copy your selected text.

> If you saved the file somewhere other than `~/Downloads`, use that path instead. If macOS still refuses, open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway** next to the message about quick.

### Windows

Run `quick_{{VERSION}}_x64_en-US.msi` or `quick_{{VERSION}}_x64-setup.exe`. If SmartScreen warns about an unrecognised app, choose **More info → Run anyway**. The build is unsigned.

### Downloads

| Platform | File |
|---|---|
| macOS one-step installer (optional) | `install-quick-macos.sh` |
| macOS quarantine fix (optional) | `fix-quarantine-macos.sh` |
| macOS, Apple Silicon | `quick_{{VERSION}}_aarch64.dmg` |
| macOS, Intel | `quick_{{VERSION}}_x64.dmg` |
| Windows (installer) | `quick_{{VERSION}}_x64-setup.exe` |
| Windows (MSI) | `quick_{{VERSION}}_x64_en-US.msi` |
