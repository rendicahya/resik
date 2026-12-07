# Releasing Resik

Resik is released as a zip archive holding `resik.exe`, attached to a GitHub
Release and installed through the `personal` Scoop bucket
(<https://github.com/rendicahya/scoop-bucket>). That bucket holds only the
manifest; this repository owns the source, release archive, and release notes.

Releases up to 0.17.0 were the PowerShell version, which is archived on the
`powershell` branch. Every later release is the Rust `resik.exe`.

## 1. Prepare the release on `main`

1. Set `version` in `rust/Cargo.toml` to a plain `MAJOR.MINOR.PATCH` version
   and run `cargo build` once so `Cargo.lock` matches. The build script
   refuses pre-release versions such as `0.2.0-dev`. `resik --version` prints
   this version.
2. Commit the change to `main` with CI passing.

## 2. Tag and build

From an up-to-date, clean `main`:

```powershell
git switch main
git pull --ff-only
git tag -a v0.1.0 -m "Resik 0.1.0"
.\tools\Build-Release.ps1
```

The build script runs `cargo build --release --locked` in `rust/`, checks that
the built `resik.exe` reports the version, and writes `dist/resik-<version>.zip`
(ignored by Git) containing `resik.exe`, `LICENSE`, and `README.md`. It prints
the archive's SHA-256. On a machine without the MSVC linker, pass
`-Toolchain stable-x86_64-pc-windows-gnu`. Builds are not byte-for-byte
reproducible, so always use the hash of the file you upload.

## 3. Publish the GitHub Release

```powershell
git push origin v0.1.0
gh release create v0.1.0 dist\resik-0.1.0.zip --title "Resik 0.1.0" --notes-file <notes.md>
```

Then verify the published asset rather than the local file:

```powershell
gh release download v0.1.0 --pattern 'resik-0.1.0.zip' --dir <empty temp dir>
Get-FileHash <empty temp dir>\resik-0.1.0.zip -Algorithm SHA256
```

## 4. Update the Scoop manifest

In the bucket repository, update `bucket/resik.json` on a feature branch with
the new `version`, `url`, and the verified `hash`. The archive holds
`resik.exe`, so the manifest's `bin` is `"resik.exe"` (the PowerShell
releases used `[["Resik.ps1", "resik"]]`). Test it before merging:

```powershell
scoop install .\bucket\resik.json
resik --version
resik --dry-run --all
scoop uninstall resik
```

The manifest declares `checkver` and `autoupdate`, so Scoop's
`checkver.ps1 -Update` tooling can propose later version bumps; still verify
the resulting hash against the published asset.
