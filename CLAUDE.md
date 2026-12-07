# CLAUDE.md — Resik

## 1. Project Overview

Resik is a native Windows cleanup utility that helps users analyze and reclaim disk space from Windows and developer-tool caches.

- **Application:** Resik
- **CLI command:** `resik`
- **Platform:** Windows 10 and Windows 11
- **Implementation:** Native PowerShell
- **Runtime dependencies:** Windows and PowerShell; no required Python, Node.js, or third-party runtime.
- **Distribution:** GitHub Releases and a personal Scoop bucket.
- **Development workflow:** direct commits to `main` (see section 12).
- **Rust port (in progress):** `rust/` holds a Rust rewrite (`resik.exe`, no crate dependencies). The PowerShell version in `src/` stays the released one until the Rust version reaches parity; see "Rust port" in section 3.

Resik prioritizes safety, transparency, predictable behavior, and user control over aggressive cleanup.

The application has two primary categories:

1. **Windows Cleanup**
2. **Developer Cleanup**

Do not turn Resik into a registry cleaner, antivirus, general system optimizer, application uninstaller, or performance-tweaking utility.

## 2. Core Engineering Principles

- Use native PowerShell and Windows capabilities.
- Prefer documented cleanup commands provided by the relevant package manager or tool.
- Separate detection, analysis, cleanup, and reporting.
- Keep modules focused, testable, and maintainable.
- Analysis must be non-destructive.
- Require explicit user intent before potentially destructive operations.
- Validate all filesystem paths before deleting anything.
- Never claim space was reclaimed without supporting measurements.
- Never invent tool commands, options, cache paths, or environment variables.
- Verify unfamiliar behavior against official documentation or actual installed-tool help.
- Handle missing tools gracefully.
- Isolate failures so one failed target does not stop unrelated targets.
- Never silently fall back from a failed native cleanup command to broad recursive deletion.
- Avoid unnecessary dependencies and abstractions.
- Preserve user data and existing repository work.

## 3. Architecture

Adapt the existing repository instead of restructuring it unnecessarily.

A reasonable initial structure is:

```
resik/
├── src/
│   └── Resik/
│       ├── Resik.ps1
│       ├── Core/
│       ├── WindowsCleanup/
│       ├── DeveloperCleanup/
│       ├── Reporting/
│       └── UI/
├── tests/
├── docs/
├── .github/
│   └── workflows/
├── README.md
├── LICENSE
└── CLAUDE.md
```

This is a guideline, not a requirement to reorganize an existing working codebase without reason.

### Current layout

- `src/Resik/Resik.ps1`: entry point. It has no param block; it dot-sources the explicit, ordered list of files in `Get-ResikSourceFile` (`Core/SourceFiles.ps1`) and passes `$args` to `Invoke-ResikCli` with `-ParallelAnalysis`. `tests/TestSetup.ps1` and the analysis workers load the same list, so a new source file is added there only.
- Parallel analysis: with `-ParallelAnalysis` (set only by `Resik.ps1`, because its targets come from the catalog), `Invoke-ResikAnalysis -WorkerSourceRoot` starts three runspaces (`Invoke-ResikParallelAnalysis`) that each load Resik, build the catalog, and take target IDs from a shared queue while the main thread does the same; results come back in target order. A target a worker cannot build or did not finish is analyzed again on the main thread, which is safe because analysis is read-only. Stopping a worker runs its `finally` blocks, so tools it started are stopped too. Tests that inject fake targets never set it, so their mocks still apply. Analysis code must therefore not depend on state set in the main session, and must not write to the console. Look up executables with `Resolve-ResikExecutable`, which searches PATH directly because `Get-Command` takes about 75 ms to report a missing command.
- `src/Resik/Core/`: `Models.ps1` (targets, results), `Arguments.ps1` (option parsing), `Selection.ps1` (`--all`/`--only`), `Analysis.ps1` (isolated, non-destructive analysis), `NativeCommand.ps1` (the shared runner from section 6), `FileSystem.ps1` (read-only path safety checks, size and free-space measurement), `Cleanup.ps1` (isolated cleanup), `Process.ps1` (closing a running app before its files are deleted: an app is a `New-ResikAppSpec` with process names, optional `-PathLike` wildcard patterns for the executable, an optional `-LockFile` it keeps locked while running (Chromium's `User Data\lockfile`, which finds it wherever it is installed), and `-IncludeChildren`; `Close-ResikAppForCleanup` asks, always, even after "accept all", never with `--force` or without a terminal, then `Stop-ResikAppProcess` stops only processes in the current session; match by path whenever a process name is ambiguous, such as Playwright's `chrome.exe` or the Claude Code CLI's `claude.exe`; tests mock `Test-ResikAppRunning` and `Stop-ResikAppProcess`), `Catalog.ps1` (registered targets), `Cli.ps1` (version, help, confirmation, orchestration, exit codes).
- `src/Resik/DeveloperCleanup/`: one file per tool, each with a header comment stating the commands used and the version they were verified against. `Uv.ps1` (`uv`), `Pip.ps1` (`pip`), `Poetry.ps1` (`poetry`, verified against Poetry's documentation and source only), `Npm.ps1` (`npm`), `Pnpm.ps1` (`pnpm`) and `Yarn.ps1` (`yarn`, Yarn 1 only), both verified against their documentation only, `Go.ps1` (`go-build`, `go-modules`, verified against Go's documentation only), `Bun.ps1` (`bun`, `bun pm cache` / `bun pm cache rm`), `NodeGyp.ps1` (`node-gyp`: node-gyp is usually only bundled in npm, so Resik deletes the version-named folders in its devdir (`npm_config_devdir`, else `%LOCALAPPDATA%\node-gyp\Cache`) like `node-gyp remove`; verified against node-gyp's source only), `NetBeans.ps1` (`netbeans-cache`, the version folders in `%LOCALAPPDATA%\NetBeans\Cache`; closing NetBeans also stops its launcher's child `java.exe`), `Deno.ps1` (`deno`, `denoDir` from `deno info --json`, then `deno clean`; Medium because it removes all of `DENO_DIR`), and `Dart.ps1` (`dart`, `dart pub cache clean --force`; Medium; Dart prints no cache path, so it reads `PUB_CACHE` or `%LOCALAPPDATA%\Pub\Cache` like pub does, and falls back to Flutter's `dart.bat`), all three verified against documentation and source only, `Composer.ps1` (`composer`, verified against Composer's documentation and source only), `Scoop.ps1` (`scoop-apps`, `scoop-cache`), `Chocolatey.ps1` (`choco`), `ChocolateyFiles.ps1` (group `Chocolatey` with `choco`: `choco-downloads` (no administrator rights; `%TEMP%\chocolatey`, plus `%WINDIR%\Temp\chocolatey` as administrator; a `cacheLocation` in `chocolatey.config` makes it report-only), and, with no `Clean` without administrator rights, `choco-logs` (rotated logs), `choco-leftovers` (Medium: `lib-bad`, `lib-bkp`, `.chocolatey` records of package versions not in `choco list`, Chocolatey's own `*.old` files), `choco-shims` (shims whose program is gone, found with `--shimgen-help`, run only on files whose version information marks them as Chocolatey shims), and `choco-installers` (Medium and `-ExplicitOnly`: installers named in `chocolateyInstall.ps1`); all are skipped while `choco.exe` runs (`Test-ResikChocolateyRunning`), and files Chocolatey uses later (`.ignore`, `<name>.zip.txt`, `.nupkg`, `chocolatey.config.backup`) are never deleted; tests point `Get-ResikChocolateyRoot` at `TestDrive`), `NuGet.ps1` (`nuget`, verified against Microsoft's documentation only, because no .NET SDK was available, and `nuget-legacy`, the `*.nupkg` files in `%LOCALAPPDATA%\NuGet\Cache`, which only NuGet 3.5 and earlier used), `Conda.ps1` (`conda`, verified against conda's documentation and source only, because conda was not installed), `HuggingFace.ps1` (`huggingface`), `PyTorch.ps1` (`torch-inductor`, `triton`; no cleanup command exists, so Resik empties the default cache folders with `Invoke-ResikMeasuredDeletion`, and a folder moved by `TORCHINDUCTOR_CACHE_DIR` or `TRITON_CACHE_DIR` is report-only; verified against the PyTorch and Triton sources only), `Playwright.ps1` (`playwright`), `JetBrains.ps1` (the analysis-only `jetbrains`, and `jetbrains-leftovers`, which deletes whole IDE version folders like `scoop-persist` does: High risk, `-ExplicitOnly`, a confirmation per version; a running IDE is closed only after `Close-ResikAppForCleanup` asks), and the analysis-only `Gradle.ps1` and `Maven.ps1`. WinGet is unsupported because it has no cache-cleaning command.
- `src/Resik/AppCleanup/`: app caches, category `Apps`. `AppCache.ps1` has the shared pieces: `Get-ResikRoamingAppDataPath` and `Get-ResikLocalLowPath` (tests point them, and `Get-ResikLocalAppDataPath`, at `TestDrive`), `Get-ResikExistingFolder` (keeps folders that pass `Test-ResikRealFolder`), `Get-ResikCheckedAppRoot`, and `Invoke-ResikAppFolderAnalysis`/`Invoke-ResikAppFolderCleanup`, which empty a folder set through `Invoke-ResikMeasuredFolderSetDeletion` (`-RemoveFolder` also deletes each emptied folder) after asking to close the app. `Chromium.ps1` describes Chromium browsers and apps with `Get-ResikChromiumSpec`: browsers (`edge` (category Windows), `chrome`, `brave`, `comet`, `vivaldi`) get one target per part from `Get-ResikChromiumPart` (`<browser>-cache`, `-code-cache`, `-gpu-cache`, and `-service-workers`, which is Medium and `-ExplicitOnly` because it removes service worker registrations and site push subscriptions), searched in every profile (a folder with `Preferences`); Electron/CEF apps (`claude-desktop`, `clickup`, `vscode` with `CachedData` and `CachedExtensionVSIXs`, `play-games`) get one `<app>-cache` target. `New-ResikChromiumTarget` builds the scriptblocks with `[scriptblock]::Create` from validated IDs, because closures cannot see script-scope functions. Service worker storage, IndexedDB, Local Storage, cookies, and history are never part of a cache target; deleting other browsers' whole profiles is still not allowed (section 4.1). `Zotero.ps1` (`zotero-cache`: `cache2` and `startupCache` in the local profiles), `Firefox.ps1` (`firefox-cache`: the same two folders in each profile in `%LOCALAPPDATA%\Mozilla\Firefox\Profiles`; Firefox is matched by install-folder `-PathLike` patterns because Playwright's Firefox is also `firefox.exe`) and `Nvidia.ps1` (`nvidia-shaders`, category Windows: `DXCache`/`GLCache` in `%LOCALAPPDATA%\NVIDIA` and `LocalLow\NVIDIA`, no app closed, files in use skipped). console summaries, returned as strings so they are testable. `Get-ResikAnalysisGroup` sorts results into Ready, ReportOnly, Skipped, Problem, and NotFound (a `Skipped` result whose message starts with `Not detected:`); the report and the picker both use it, so keep that message prefix for missing tools. Both leave NotFound targets out; `Format-ResikSummary -ShowNotFound` (used with `--only`) names them on one line. `Format-ResikCleanupSummary` groups cleanup results the same way (Cleaned, Partly cleaned, Failed, Not cleaned) and drops details of successful targets that only repeat the command or folder already printed (`Test-ResikRoutineDetail`). Reports take `-Width` (`Get-ResikReportWidth`, 0 when output is redirected so logs keep every detail), shorten the user profile to `~` (`ConvertTo-ResikDisplayText`), and use plain words instead of internal status names.
- `tools/Build-Release.ps1`: builds the release archive. `docs/RELEASING.md`: the release and Scoop procedure.
- `src/Resik/UI/TargetPicker.ps1`: the interactive picker. State (`New-ResikPickerState`), key handling (`Invoke-ResikPickerKey`), and screen text (`Format-ResikPickerScreen`) are pure functions; only `Show-ResikTargetPicker`, `Read-ResikPickerKey`, `Read-ResikPickerEvent`, `Enable-ResikPickerMouse`/`Disable-ResikPickerMouse`, and the small console wrappers touch the console, so tests mock those. Targets with the same `-Group` (`New-ResikTarget`; each browser's parts, and `edge-profile` with Edge; Chocolatey's targets) are drawn under a heading row: `State.Items` holds targets in display order, `State.Rows` the drawn rows (`Kind` `Group` or `Item`), and `Cursor` indexes `Rows`; toggling a heading selects its parts except `-ExplicitOnly` ones, or clears them. The screen is never taller than the window minus one line (`Format-ResikPickerScreen -Height`, from `Get-ResikConsoleHeight`), because drawing past the bottom scrolls the window and breaks the redraw in place: when the rows do not fit, only the rows from `State.Top` are drawn (`Update-ResikPickerScroll` keeps the cursor among them), and the lines above and below the list say how many are hidden. Mouse input uses `GetConsoleMode`/`SetConsoleMode`/`ReadConsoleInputW` through `Add-Type` (`Get-ResikConsoleInputSource`, FullLanguage only), turns Quick Edit off while the picker runs and restores the mode in `finally`; a click is mapped to a row through each screen line's `Row`. `tests/TestSetup.ps1` redefines `Enable-ResikPickerMouse` to return `$null`, so tests never change the console mode.
- `src/Resik/UI/Spinner.ps1`: the progress spinner (`Start-ResikSpinner`, `Set-ResikSpinnerMessage`, `Stop-ResikSpinner`). It draws from a separate runspace, so it keeps moving while the main thread is blocked by a native command or a size measurement. `Invoke-ResikAnalysisWithSpinner` (`Cli.ps1`) shows it during analysis with the current target's name, and `Invoke-ResikMeasuredCommand` shows it while measuring and while the clean command runs.
- `src/Resik/WindowsCleanup/`: `RecycleBin.ps1` (`recycle-bin`, `Clear-RecycleBin`, High risk and `-ExplicitOnly`; measures only `$`-prefixed items in the user's own `<drive>:\$Recycle.Bin\<SID>` folders), `ShaderCache.ps1` (`directx-shaders`, `%LOCALAPPDATA%\D3DSCache`), `ThumbnailCache.ps1` (`thumbnails`, only `thumbcache_*.db` in `%LOCALAPPDATA%\Microsoft\Windows\Explorer`), `Screenshots.ps1` (`screenshots`, user files rather than a cache, so High risk and `-ExplicitOnly`; the folder comes from `shell:Screenshots`, only image files directly inside it are deleted with its own `Remove-ResikScreenshotFile`, and a folder inside OneDrive gets no `Clean`, so it is report-only), `WindowsUpdate.ps1` (`windows-update`, `Dism.exe /Online /Cleanup-Image /StartComponentCleanup`, never `/ResetBase`), and `DeliveryOptimization.ps1` (`delivery-optimization`, Windows' DeliveryOptimization module: sizes from `Get-DeliveryOptimizationStatus`, cleanup with `Delete-DeliveryOptimizationCache -Force` (never `-IncludePinnedFiles`, its `Write-Host` output discarded with `6>$null`), skipped while a file is downloading; no administrator rights needed; tests mock `Get-ResikDeliveryOptimizationFile` and `Clear-ResikDeliveryOptimizationCache`), `DiskCleanup.ps1` (runs Disk Cleanup items, one or several per target: `Invoke-ResikDiskCleanupItem` uses `cleanmgr.exe /sagerun:<n>` with a slot from 6100 to 6199 that no `VolumeCaches` key has, writes `StateFlags<n>` = 2 on that item and 0 on every other item, and removes each value it wrote in `finally`; it measures the items' `Folder` entries that are real folders inside the target's `-Root`, plus the files and folders the target passes as `-MeasurePath` (`Measure-ResikPathSet` also counts single files), or nothing with `-Unmeasured` (estimate `$null`; the result is the free-space change), and never deletes them itself; administrator rights are required, so its targets have no `Clean` without them; `tests/TestSetup.ps1` redefines `Set-ResikVolumeCacheStateFlag` and `Remove-ResikVolumeCacheStateFlag` to throw, so tests must mock them, and also mock `Get-ResikVolumeCacheHandler`), used by `Defender.ps1` (`defender`, Low: the "Windows Defender" item, root `%ProgramData%\Microsoft\Windows Defender`) and `ErrorReports.ps1` (`error-reports`, Low: the "Windows Error Reporting Files" item, shown as "Windows error reports and feedback diagnostics", root `%ProgramData%\Microsoft\Windows\WER`), `MemoryDumps.ps1` (`memory-dumps`, Low: "System error memory dump files" and "System error minidump files", measuring `*.dmp` directly in `%WINDIR%` and `%WINDIR%\Minidump`; and `crash-dumps`, Low, no administrator rights: Resik deletes `*.dmp` directly in `%LOCALAPPDATA%\CrashDumps`, WER's documented default LocalDumps folder), and `WindowsSetup.ps1` (`windows-setup-files`, Low, `-Unmeasured`: "Temporary Setup Files" and "Windows Upgrade Log Files", whose files Windows does not list; `windows-old`, High and `-ExplicitOnly`: "Previous Installations", measuring `%SystemDrive%\Windows.old` when it is a real folder); tests point `Get-ResikMemoryDumpRoot` and `Get-ResikPreviousWindowsPath` at `TestDrive`; Disk Cleanup's temporary internet files and thumbnails are `ie-cache` and `thumbnails`, which work without administrator rights, `Edge.ps1` (`edge-profile`, High and `-ExplicitOnly`, deletes all of `%LOCALAPPDATA%\Microsoft\Edge\User Data` with `Remove-ResikDirectoryTree` after one confirmation like `jetbrains-leftovers`, then asks to close a running Edge; Edge's cache parts are Chromium targets in `AppCleanup/`), and `InternetCache.ps1` (`ie-cache`, empties only the 8-character WinINet folders in `INetCache\IE` and `INetCache\Low\IE`, keeping `container.dat`, cookies, history, and Office's `Content.MSO`/`Content.Word`; `RunDll32 InetCpl.cpl,ClearMyTracksByProcess` is undocumented, so it is not used). `TempFiles.ps1` (`temp-files`, Low: files created and last written more than 7 days ago in `TEMP`, which must be named `Temp` or `Tmp`, plus `%WINDIR%\Temp` only as administrator; old empty subfolders are pruned; TEMP is a protected path, so the location uses `-AllowProtectedRoot`, which drops only that one path from the protected list for single-file deletion) and `WindowsLogs.ps1` (`windows-logs`, Low, no `Clean` without administrator rights like `windows-update`: `%WINDIR%\Logs\CBS\CbsPersist_*` older than a day, `DISM\*.log`/`*.bak` and `WindowsUpdate\*.etl` older than 7 days; nothing else in `Logs`) use `New-ResikAgedFileLocation` and `Invoke-ResikMeasuredAgedDeletion` (`Core/Cleanup.ps1`), built on `Get-ResikAgedFile`, `Remove-ResikAgedFile`, and `Remove-ResikEmptyFolder` (`Core/Deletion.ps1`); tests point `Get-ResikUserTempPath`, `Get-ResikWindowsTempPath`, and `Get-ResikWindowsLogRoot` at `TestDrive`. IE and the app caches use `Invoke-ResikMeasuredFolderSetDeletion` (`Core/Cleanup.ps1`) to empty several folders as one measured result, and `Test-ResikRealFolder` (`Core/FileSystem.ps1`) to reject folders reached through a link. The shader and thumbnail caches have no command, so they use `Invoke-ResikMeasuredDeletion` (`Core/Cleanup.ps1`), which deletes through `Remove-ResikDirectoryContent` and reports files in use as `PartialSuccess`. `windows-update` needs administrator rights: `New-ResikWindowsUpdateTarget` gives it no `Clean` unless `Test-ResikAdministrator` is true, so it shows as report-only with the reason, and its `Clean` checks again. It is created with `-ListFirst`, so the report and the picker list it first in its section although its size is unknown (it often frees the most space). Tests point `Get-ResikLocalAppDataPath`, `Get-ResikRecycleBinFolder`, `Get-ResikScreenshotsFolder`, and `Get-ResikDismPath` at `TestDrive` and mock `Clear-ResikRecycleBin` and `Test-ResikAdministrator`.

A target is created with `New-ResikTarget` and has `Detect`, `Analyze`, and an optional `Clean` scriptblock (without `Clean` it is analysis-only). `Clean` must re-resolve and re-validate what it removes rather than trust the earlier analysis, and returns `Status`, `Details`, `MeasuredBytes`, and `FreeSpaceChangeBytes`. Register it in `Get-ResikTargetCatalog` and list it in the help text's `Targets:` section.

The uv target shows the pattern for tool-managed caches: ask the tool for its cache location, validate it with `Get-ResikPathSafetyIssue` plus a tool-specific marker (uv's `CACHEDIR.TAG`), then pass the validated path back to the tool's own clean command (`--cache-dir`), so the tool cleans exactly what was checked. Run the clean command through `Invoke-ResikMeasuredCommand` (`Core/Cleanup.ps1`), which measures the given folders and free space before and after and classifies the result. Tools that read project files from the current folder (pnpm, Yarn, Go) run with `-WorkingDirectory (Get-ResikToolWorkingDirectory)`, the user profile folder. When a command removes an amount that cannot be predicted (`pnpm store prune`), report the size in `Details` and leave `EstimatedBytes` `$null`. Measure only what the command actually removes (pip: `http`, `http-v2`, `wheels`; npm: `_cacache`). When a tool reports neither a location nor a size (Chocolatey), leave the estimate and measurements `$null` rather than guessing a path. When a tool has a JSON preview, prefer it over parsing text (`conda clean --dry-run --json`, `hf cache prune --dry-run --format json`); hf's default output changes when it thinks an AI agent runs it, so always pass `--format json`. Paths read from environment variables or configuration files go through `Expand-ResikConfiguredPath` and then `Get-ResikPathSafetyIssue`.

A target without a documented, safe cleanup command (Gradle, Maven, JetBrains) is analysis-only: it has no `Clean`, its analysis reports the size and says how to clean it by hand, and `Format-ResikSummary -Targets` leaves it out of the reclaimable total. When Resik must delete files itself, use `Remove-ResikDirectoryTree` (`Core/Deletion.ps1`), never `Remove-Item -Recurse`, which can follow junctions in Windows PowerShell 5.1. It requires a `-Scope` folder that the path must be strictly inside, removes links without entering them, and reports items it could not delete. To empty a folder but keep it, use `Remove-ResikDirectoryContent`, which applies the same rules to each matching item. `scoop-persist` uses the tree removal directly: Scoop has no command for leftover persist data, the data belongs to the user, so the target is High risk, `-ExplicitOnly` (never chosen by `--all` or "select all"), and asks about each folder through `Read-ResikConfirmation` only when its `Clean` context has `CanPrompt`; `--force` never answers those questions.

Functions take their dependencies as parameters (for example, `Invoke-ResikCli -Targets`) rather than reading global state, so tests can inject fake targets.

### Rust port

`rust/` is a Cargo binary crate (`resik`, edition 2024) that ports the PowerShell version module by module. It is not released yet: releases, the Scoop manifest, and the README still describe the PowerShell version. Every rule in this file (safety model, native tool commands, dry-run guarantees, confirmation, `--force` limits, never elevating) applies to it unchanged; only the language, build, and tests differ.

- Behavior must match the PowerShell version: same options, messages, exit codes, report layout, and target behavior. When porting a function, read the PowerShell original and its tests; when in doubt about output, run the PowerShell function with the same input and use its output as the expected value (the report tests were checked this way).
- No dependencies. The few Win32 calls (known folders, free space, drives, console width, height, cursor, colors, and input mode, reading console input, elevation check, user SID, emptying the Recycle Bin, HKLM registry access, process snapshot/path/session/terminate, Ctrl+C handler, file version information) are declared in `src/win.rs` with `#[link]`, so it builds with both the MSVC and the GNU toolchain; only libraries the GNU toolchain ships import libraries for can be linked (version.dll is not one, so `win::file_version` loads it from System32 with `LoadLibraryExW`). Add new Win32 calls there.
- Layout: `main.rs` (entry; a panic hook that prints nothing, because a target's panic becomes its Failed result), `cli.rs` (help, version, orchestration, exit codes; output through the `Host` trait in `console.rs`, so tests use `TestHost`; `interactive_run` is Invoke-ResikInteractiveRun), `picker.rs` (TargetPicker.ps1), `spinner.rs` (Spinner.ps1: a drawing thread instead of a runspace; `Spinner::start` draws only when standard output is a console, never in test builds, where `spinner::testing::record` captures its messages; dropping it or Ctrl+C clears the line and restores the cursor; `cli::analyze_with_spinner` is Invoke-ResikAnalysisWithSpinner, and the measured cleanup helpers in `cleanup.rs` start it like Cleanup.ps1 does), `args.rs` (`OPTION_SPECS`, the single source of truth for options), `selection.rs`, `model.rs` (`Target` trait, `TargetMeta`, `TargetResult`, `CleanOutcome`, and the test-only `FakeTarget`), `analysis.rs` (runs `detect`/`analyze` on 4 threads, isolates errors and panics, keeps target order), `filesystem.rs` (protected paths, `path_safety_issue`, `expand_configured_path`, measurement, `is_real_folder`), `deletion.rs` (tree and content removal without following links, aged files, empty folders), `native.rs` (`resolve_executable`, `run`, the batch-argument check, process-tree stop on timeout and Ctrl+C), `process.rs` (Process.ps1: `AppSpec`, finding an app's processes in this session, the lock-file check, stopping them, and `AppControl::close_for_cleanup`; `console::confirm` is Read-ResikConfirmation), `cleanup.rs` (`MeasuredCommand`, `measured_deletion`, `measured_folder_set_deletion`, `measured_aged_deletion`, `clean_target`), `report.rs` (the console reports), `xml.rs` (a small well-formedness-checking XML reader for configuration files such as `chocolatey.config`; DTDs are refused), `catalog.rs` (registered targets, in the PowerShell catalog's order), `targets/` (one module per target or target family, named after its PowerShell file, which its header names; `targets/mod.rs` has shared helpers), `util.rs`.
- A target implements `Target`: `detect` and `analyze` are read-only, may run on several threads at once, and must not print; `can_clean` false means analysis-only; `clean` re-validates what it removes. Register it in `catalog.rs` (the help text lists the catalog). Add each target's notes back to the help text as it is ported. Where the PowerShell tests mock a path or check (`Get-ResikLocalAppDataPath`, `Test-ResikAdministrator`, `Get-ResikProtectedPath`), the Rust target has an `Option` field that is `None` in production and set by its tests (see `targets/temp_files.rs`); port the PowerShell tests for the target with the same fixtures and expectations.
- Ported targets: `recycle-bin` (calls `SHEmptyRecycleBinW` with the arguments PowerShell's `Clear-RecycleBin -Force` passes, so its description and `Running:` line name that function instead of the cmdlet; tests inject the folders and the emptier), `screenshots` (`FOLDERID_Screenshots`; `can_clean` is false inside OneDrive), `directx-shaders`, `thumbnails`, `temp-files`, `windows-update` (`Dism.exe` from System32, since `resik.exe` is 64-bit; tests inject the runner), `windows-logs` (both `can_clean` false without administrator rights, and `clean` checks again), `delivery-optimization` (runs the DeliveryOptimization module's cmdlets in System32's `powershell.exe` with fixed `-Command` scripts, because they are Windows' only interface besides WMI; the module loads even under the Restricted execution policy; tests inject the file list and the delete), `defender`, `error-reports`, `memory-dumps`, `windows-setup-files`, `windows-old` (Disk Cleanup items: `targets/disk_cleanup.rs` has `DiskCleanupTarget`, built by a function in each target's file, and the `VolumeCaches` trait for the registry; tests inject a `FakeCaches` and a runner, and `RegistryKey::set_dword`/`delete_value` in `win.rs` always fail in test builds, so tests can never write the registry), `crash-dumps`, `ie-cache`, `nvidia-shaders`, the Chromium targets (`targets/chromium.rs`: the four parts of `edge`, `chrome`, `brave`, `comet`, and `vivaldi`, and `claude-desktop-cache`, `clickup-cache`, `vscode-cache`, `play-games-cache`), `edge-profile` (`targets/edge.rs`), `firefox-cache`, `zotero-cache`, `netbeans-cache`, `uv`, `pip`, `poetry`, `conda`, `huggingface`, `torch-inductor`, `triton`, `npm`, `pnpm`, `yarn`, `bun`, `node-gyp`, `deno`, `composer`, `go-build`, `go-modules`, `dart`, `playwright`, `scoop-apps`, `scoop-cache`, `scoop-persist`, `choco` (`targets/chocolatey.rs`), and `choco-downloads`, `choco-logs`, `choco-leftovers`, `choco-shims`, and `choco-installers` (`targets/chocolatey_files.rs`: one `ChocoFiles` per kind; tests point `ChocolateyInstall` at a temporary folder through `Env::fake` and set `administrator`, `running`, `major_version`, `is_shim`, and the temp folders; the shim check reads version information with `win::file_version`, like .NET's FileVersionInfo), `nuget`, `nuget-legacy` (`targets/nuget.rs`), `jetbrains-leftovers` and the analysis-only `jetbrains` (`targets/jetbrains.rs`; tests set the roots, `running_ides`, and `apps`), and the analysis-only `gradle` and `maven` (`maven.rs` reads `settings.xml` with `xml.rs`) (`targets/mod.rs` has `tool_line`, `tool_clean`, and `measured_analysis` for tools that print a cache path and have a clean command; `native::note_working_directory` records the working directory of a faked run, so tests check that project-aware tools run in the user profile with `native::testing::working_directories`; targets that read environment variables take a `targets::Env`, which tests fill with `Env::fake` so the real environment is never changed; `json.rs` reads tool JSON output, keeping object members in order; `json::first_object` is ConvertFrom-ResikFirstJson; `cleanup::join_outcomes` is Join-ResikPoetryOutcome). `targets/app_cache.rs` holds the AppCache.ps1 helpers (`local_low`, `roaming_app_data`, `checked_app_root`, `existing_folders`, `subfolders`, `profile_caches`, `app_root_detection`, `folder_analysis`, `folder_cleanup`; an `OwningApp` makes them note a running app and ask to close it) and `AppFolderTarget`, the shared target of Firefox.ps1, Zotero.ps1, and NetBeans.ps1 (a root under `%LOCALAPPDATA%`, a candidate-folder function, an `AppSpec`), built by a function in each target's file. A target that asks questions or closes apps has an `apps: AppControl` field: tests set it from `process::testing::FakeApps` (the Rust form of mocking Test-ResikAppRunning, Stop-ResikAppProcess, and Read-ResikConfirmation), and in test builds an unset `AppControl` panics instead of touching real processes or the console, while `win::terminate_process` never stops anything. Every target is ported, in the PowerShell catalog's order, and `--dry-run --all` printed the same report as the PowerShell version on the development machine. The picker and its numbered fallback are ported (`picker.rs`: `new_state`, `apply`, and `format_screen` are pure; `show` draws through the `Screen` trait, `ConsoleScreen` is the real console (mouse input through `ReadConsoleInputW`, Quick Edit off, cursor hidden, colors through `SetConsoleTextAttribute`; dropping it or Ctrl+C restores the console), and tests use `picker::testing::FakeScreen` through `TestHost::screen` and `TestHost::picker_mode`); its first screen matched the PowerShell picker's on the development machine. The spinner is ported; with four analysis threads it names every target being analyzed, as the parallel PowerShell analysis does. The PowerShell version has no JSON reports yet (`--report-path` prints `--report-path is not implemented yet.` and exits `2`), and neither has the Rust version, so the port has reached parity. The crate has no blanket `dead_code` allowance: an item only tests use is `#[cfg(test)]`, and `Status::Unknown` and `TargetMeta::category`, which the documented model requires but nothing reads yet (as in the PowerShell version), carry their own `#[allow(dead_code)]`.
- Arguments: an exe gets its arguments from Windows, so the PowerShell version's rejoining of `uv,pip` is not needed; `tests/cli.rs` checks the three value forms end to end. PowerShell 5.1 and 7 both pass `--only uv,pip` to an exe as one argument (checked by hand).

### Module responsibilities

- **Core:** target registration, orchestration, path validation, shared result models, and error handling.
- **WindowsCleanup:** Windows-specific cleanup targets.
- **DeveloperCleanup:** package-manager, IDE, AI/ML, and other developer-tool targets.
- **Reporting:** console summaries and optional JSON reports.
- **UI:** interactive target selection and terminal presentation.
- **Tests:** isolated tests for analysis, selection, path safety, command execution, and reporting.

Each cleanup target should expose consistent metadata and behavior:

- Stable target ID.
- Display name and category.
- Availability and detection status.
- Risk level.
- Description of what will be removed.
- Estimated reclaimable size, if measurable.
- Analysis operation.
- Cleanup operation.
- Execution result and diagnostics.

Use consistent PowerShell interfaces or conventions. Do not introduce an elaborate plugin framework without a real need.

## 4. Cleanup Categories

Implement targets incrementally. Do not implement every target in one massive change.

### 4.1 Windows Cleanup

Potential targets:

- Recycle Bin.
- Windows and user temporary files in carefully scoped locations.
- Thumbnail cache.
- DirectX shader cache.
- Other well-understood, disposable Windows caches.

Safety requirements:

- Distinguish user-owned temporary files from system-managed locations.
- Prefer supported Windows cleanup mechanisms when available.
- Do not broadly delete Windows directories.
- Skip locked or inaccessible files and report the reason.
- Do not automatically elevate privileges.
- Do not delete restore points, documents, application data, browser profiles, or arbitrary system files. The one approved exception is `edge-profile`, which the owner asked for (people who do not use Edge): it deletes Microsoft Edge's whole `User Data` folder, is High risk and `-ExplicitOnly`, asks before deleting, and asks again before closing a running Edge. Do not extend this to other browsers without the owner's explicit approval.
- Treat Recycle Bin cleanup as destructive and require explicit confirmation.
- Explain that cleaned caches may be regenerated.

### 4.2 Developer Cleanup

Organize targets independently so they can be added, tested, and maintained separately.

#### Python and machine learning

- uv
- pip
- Conda
- Hugging Face Hub cache
- PyTorch compilation caches, including TorchInductor
- Triton compilation cache

#### Windows package managers

- Scoop
- Chocolatey
- WinGet

#### JavaScript and browser automation

- npm
- Playwright browser installations

#### Java and .NET

- Maven
- Gradle
- NuGet and .NET caches

#### IDEs

- JetBrains IDE caches, including multiple products and versions.

Potential future targets include pnpm, Yarn, and Cargo.

Do not assume every target is safe to clean in every environment.

## 5. Preferred Cleanup Mechanism: Native Tool Commands

**For Developer Cleanup, prefer the package manager's or tool's own documented cache-cleaning commands over manually deleting cache directories.**

This is a core architectural requirement.

### Required decision order

For each target:

1. Detect whether the tool is installed.
2. Identify its executable, version, and relevant configuration where practical.
3. Verify supported cache-inspection and cleanup commands using official documentation or installed-tool help.
4. Prefer the tool's native commands for inspection and cleanup.
5. Use a documented preview or dry-run option when available.
6. If no safe native cleanup command exists, evaluate whether narrowly scoped filesystem cleanup can be implemented safely.
7. If neither approach is verifiably safe, provide analysis-only behavior or mark the target unsupported.

Never invent commands or silently fall back to broad deletion.

### 5.1 uv

Prefer:

```
uv cache dir
uv cache clean
```

Verify availability and behavior against the installed version.

Do not remove virtual environments, project files, or installed dependencies.

### 5.2 pip

Prefer:

```
python -m pip cache info
python -m pip cache purge
```

The executable and interpreter must correspond to the intended Python installation.

Account for multiple Python installations where practical. Do not remove virtual environments or installed packages.

### 5.3 Conda

Prefer documented `conda clean` operations.

Use:

```
conda clean --all --dry-run
```

only when the installed version supports the option and its documented behavior is appropriate.

Do not use `--force-pkgs-dirs` by default. Explain risks associated with package caches and shared environments.

### 5.4 Scoop

Use the following Scoop cleanup commands as separate operations:

```
scoop cleanup *
scoop cache rm *
```

- `scoop cleanup *` cleans up old versions of installed Scoop applications where supported.
- `scoop cache rm *` removes cached downloads where supported.
- Verify the installed Scoop version and command syntax before execution.
- Treat these as two distinct cleanup operations with separate results.
- Do not combine them into an opaque operation that hides partial failures.
- Do not remove installed applications.
- Make the scope and consequences clear to the user before execution.
- Use an analysis or preview mechanism only if Scoop actually supports one for the relevant operation.
- Do not execute these commands during `--dry-run`.
- Do not assume that these Scoop commands support a dry-run or preview option.

When executing native commands, capture the exit code and diagnostic output. If one command fails, report the failure and handle the other operation according to the user's selected targets and the safety policy.

### 5.5 Chocolatey

Verify supported cache-related operations against the installed version and official documentation.

Do not assume `%TEMP%` is Chocolatey's cache. Do not remove installed packages or required metadata.

### 5.6 WinGet

Do not invent a universal WinGet cache-cleaning command.

Implement only verified, supported operations. If a safe operation cannot be established, provide analysis-only behavior or mark the target unsupported.

### 5.7 npm

Prefer:

```
npm cache verify
npm cache clean --force
```

Detect the effective cache directory through npm configuration. Never delete `node_modules`, project directories, or package manifests.

### 5.8 Maven

Detect the configured local repository where practical.

Do not delete the entire `.m2/repository` by default. Use conservative, explicitly scoped cleanup.

### 5.9 Gradle

Respect the applicable configuration and cache locations.

Do not delete the entire `.gradle` directory. Restrict deletion to verified disposable caches or use analysis-only behavior.

### 5.10 NuGet and .NET

Prefer supported commands such as:

```
dotnet nuget locals all --list
```

Use the appropriate documented cache-clearing operation for selected locations.

Treat the global packages directory as a special case because it can contain packages required by existing projects. Never remove SDKs, runtimes, or project dependencies.

### 5.11 Hugging Face

- Respect `HF_HOME`, `HF_HUB_CACHE`, and the effective cache location.
- Use supported cache listing and pruning commands when available.
- Prefer pruning unused cached revisions over deleting the entire cache.
- Do not indiscriminately remove models, datasets, or user-managed artifacts.
- Verify CLI compatibility against the installed version.

### 5.12 PyTorch and Triton

Respect applicable configuration and environment variables, including:

- `TORCHINDUCTOR_CACHE_DIR`
- `TRITON_CACHE_DIR`

Only clean directories confirmed to contain disposable compilation artifacts. Do not remove model checkpoints, datasets, environments, or project files.

### 5.13 JetBrains IDEs

- Detect cache directories for multiple products and versions.
- Restrict cleanup to confirmed cache locations.
- Preserve settings, plugins, projects, and Local History.
- Explain that IDEs may need to rebuild indexes after cleanup.

### 5.14 Playwright

- Respect `PLAYWRIGHT_BROWSERS_PATH` and supported configured locations.
- Do not treat browser installations as ordinary disposable caches.
- Browser removal must be a separately selected, explicitly explained operation.
- Warn that browsers may need to be downloaded again.
- Never delete arbitrary directories merely because their names contain `playwright`.

## 6. Native Command Execution Requirements

Create a shared mechanism for running external tools safely.

It should:

- Use a known executable path or a verified executable resolved from the environment.
- Pass arguments safely without constructing executable command strings from untrusted input.
- Capture stdout, stderr, exit code, and duration where practical.
- Support appropriate timeouts.
- Distinguish command-not-found, timeout, nonzero exit code, and successful execution.
- Avoid shell injection.
- Avoid exposing secrets in logs or reports.
- Respect user cancellation where feasible.
- Report the exact operation attempted without unnecessarily dumping sensitive output.

Never interpret the existence of a command containing `cache` as proof that it is safe.

Never silently switch to recursive directory deletion after a native command fails.

## 7. Safety Model

### Analysis must be non-destructive

Analysis may:

- Detect installed tools.
- Read supported configuration.
- Enumerate candidate paths.
- Measure directory sizes where practical.
- Identify unsupported or ambiguous targets.
- Explain what cleanup would do.

Analysis must not delete or modify cache contents.

### Filesystem path validation

Before filesystem deletion:

- Normalize and validate the target path.
- Confirm that it belongs to the expected target-specific scope.
- Reject filesystem roots, drive roots, user profile roots, Windows system roots, and other protected locations unless a narrowly scoped, explicitly supported operation requires them.
- Detect and safely handle symbolic links, junctions, and reparse points.
- Never recursively follow links outside the approved scope.
- Reject ambiguous, malformed, or unexpectedly broad paths.
- Handle races and inaccessible files defensively.
- Never pass an unchecked path from an environment variable directly into a recursive deletion command.

An environment variable is not proof that a path is safe.

### Confirmation and privileges

- Never automatically request administrator privileges.
- Do not change PowerShell execution policy or modify PATH.
- Require clear confirmation for destructive operations.
- Explain the selected target and consequences before confirmation.
- `--force` may bypass only explicitly documented confirmation prompts.
- `--force` must never bypass path validation, target restrictions, safety checks, or unsupported-operation checks.

## 8. CLI Requirements

The CLI command is `resik`. Resik uses GNU-style options: a double-dash long form for every option, plus a single-letter short form for common ones. All option names are lowercase and case-sensitive, consistently in the implementation, help output, documentation, examples, and tests.

Use these command examples:

```powershell
resik --help
resik --version
resik
resik --dry-run
resik --all
resik --only uv,pip,scoop
resik --non-interactive --all --dry-run
resik --report-path .\resik-report.json
```

### Options

- `-h`, `--help`: Show usage and supported options.
- `-v`, `--version`: Show the application version.
- `-n`, `--dry-run`: Analyze selected targets without performing cleanup.
- `-a`, `--all`: Select all supported, eligible cleanup targets.
- `-o`, `--only <ids>`: Select specific target IDs.
- `--non-interactive`: Disable interactive prompts and require explicit selection where needed.
- `--report-path <path>`: Write an optional JSON report to the specified path.
- `-f`, `--force`: Bypass only explicitly documented confirmation prompts. Never bypass safety checks.

Value options accept `--only uv,pip`, `--only=uv,pip`, and `-o uv,pip`. Short options cannot be bundled (`-na` is an error). Single-dash long forms such as `-dryrun` and differently cased forms such as `--Help` are rejected with a suggestion of the correct spelling.

PowerShell's parameter binder cannot declare `--name` options, so `Resik.ps1` has no param block and parses `$args` itself (`Core/Arguments.ps1`). `Get-ResikOptionSpec` is the single source of truth for option names. Parsing must behave identically when invoked in-process (Scoop's `.ps1` shim; PowerShell turns `uv,pip` into an array and splits `--only=uv,pip` at the comma) and through `powershell -File` (Scoop's `.cmd` shim). PowerShell consumes a bare `--` before the script sees it, so do not rely on `--` as an end-of-options marker.

Validate incompatible arguments and unknown target IDs. Display actionable errors instead of silently ignoring invalid input.

### Cleanup confirmation

Without `--dry-run`, Resik analyzes the selected targets, prints the cleanup plan (`Format-ResikCleanupPlan`: one row per target with ID, estimate, risk, and name; only High-risk targets repeat their description, since the analysis report above already gave the details), and asks `Clean these targets?` (`Read-ResikCleanupAnswer`: `y` is Yes, `a` is All, anything else No). That is the only prompt `--force` skips. `a` (accept all) also sets `AcceptAll` in the `Clean` context (only with `CanPrompt`), so targets that ask about each folder (`scoop-persist`, `jetbrains-leftovers`) print each one instead of asking; `--force` never sets it. With `--non-interactive`, or when `Test-ResikInteractiveInput` is false (redirected input), cleanup without `--force` exits `2` before anything is cleaned. Only targets whose analysis returned `AnalysisOnly` and that have `Clean` are cleaned. A declined prompt exits `0`; a `Failed` or `PartialSuccess` cleanup exits `1`.

### Dry-run guarantees

`--dry-run` must never execute a destructive cleanup operation.

For native tools:

- Run only commands documented as inspection, listing, or preview operations.
- Do not invoke cleanup commands and assume they will merely report their intended changes.
- If a tool has no safe preview capability, report that the exact cleanup result cannot be previewed.
- Do not delete files or change package-manager state.

### Interactive target selection

Provide keyboard-driven selection:

- Up/Down: Navigate.
- Space or a left click: Toggle selection (the wheel moves the cursor).
- A: Select all eligible targets.
- N: Deselect all.
- Enter: Confirm selection.
- Q or Escape: Cancel.

Show the target name, category, availability, risk level, and estimated reclaimable space when available.

If interactive terminal features are unavailable, use a numbered-list fallback or require explicit non-interactive arguments.

### Progress display

Any step that can take more than a moment (analysis, measuring a cache, waiting for a tool's clean command) shows a spinner with a message naming the current step and its elapsed seconds. It is shown only when `Test-ResikSpinnerSupported` is true: a `ConsoleHost`, output not redirected, a readable window width, and `FullLanguage` mode. Otherwise `Start-ResikSpinner` returns `$null` and the other spinner functions do nothing, so redirected output and logs never contain spinner frames. The spinner never replaces the plain lines that say what is happening (`Analyzing targets...`, `Running: <command>`); those still appear in logs.

### Interactive picker flow

Without `--all` or `--only` (for example bare `resik`, `resik --dry-run`, or `resik --force`), Resik analyzes every target and opens the picker (`Invoke-ResikInteractiveRun`). Only targets whose analysis returned `AnalysisOnly` and that have `Clean` can be selected; others are shown as `[-]` with the reason. Nothing is preselected. `Get-ResikPickerMode` chooses `Keys` (the full picker, in a console host), `Numbered` (typed numbers, for hosts without key input), or `None` (redirected input), in which case Resik exits `2` before analyzing. A picked selection still goes through the cleanup confirmation below. `--non-interactive` without a selection is a usage error.

## 9. Result Model and Reporting

Use consistent statuses:

- `Success`
- `PartialSuccess`
- `Failed`
- `Skipped`
- `AnalysisOnly`
- `Unsupported`
- `Unknown`

Each result should include the target, operation, status, useful diagnostics, and timing where practical.

Distinguish:

1. **Estimated reclaimable space:** estimated during analysis.
2. **Measured cache reduction:** observed change in the target's cache contents.
3. **Net free disk-space increase:** observed change in available disk space, which can differ due to concurrent activity.

Never label estimates as actual reclaimed space.

### JSON reports

When `--report-path` is specified:

- Produce valid JSON with a documented schema.
- Include application version, timestamp, selected targets, statuses, and measurements where available.
- Distinguish missing measurements from zero.
- Exclude credentials, secrets, and unnecessary personal information.
- Validate the destination path.
- Do not overwrite existing reports without appropriate protection or explicit consent.
- Report failures to write the report.

## 10. Testing Requirements

Use Pester for development tests when available. It is not a runtime dependency for ordinary users.

Tests must not clean real user caches or delete actual Windows files.

Use temporary directories and mocked external commands for destructive-operation tests.

At minimum, test:

- Target registration and discovery.
- Missing tools and unsupported targets.
- CLI parameter validation.
- Interactive selection logic.
- Dry-run non-destructive behavior.
- Path validation and protected-path rejection.
- Symbolic links, junctions, and reparse points.
- Native command argument handling.
- Native command exit codes, timeouts, and error output.
- Per-target failure isolation.
- Result status classification.
- JSON report validity and write failures.
- Existing-file overwrite protection.
- Locked and inaccessible files.
- Separation of estimates from measured results.

For Scoop, verify that:

- The cleanup and download-cache operations are represented as separate targets or separately reported operations.
- The expected command and argument lists are passed correctly.
- Commands are not executed in dry-run mode.
- A failed operation is reported accurately.
- Tests do not execute actual Scoop cleanup commands.

Add GitHub Actions CI for automated tests and static checks. CI must not perform real cleanup operations or require access to developer machines.

Never claim a test passed unless it was executed and its results inspected.

### Test conventions

- Tests require Pester 5. Windows ships Pester 3.4, whose syntax is incompatible; import Pester 5 explicitly (`Import-Module Pester -MinimumVersion 5.5.0`).
- Every test file dot-sources `tests/TestSetup.ps1` in `BeforeAll`. It loads the same source files as `Resik.ps1`, enables the same strict mode, and provides `New-TestTarget` for fake targets.
- CLI behavior that depends on how arguments arrive must also be tested end to end, by running `Resik.ps1` in a child process both with `-File` and in-process with `&`, matching Scoop's two shims.
- Assert exact error messages where a wildcard could hide a missing value. In `-like` patterns, `?` and `*` are wildcards.
- `Cli.Tests.ps1` checks that every `resik ...` example in `README.md`, `docs/RELEASING.md`, and the help text uses only real options. Keep examples on lines that start with `resik`.
- CI (`.github/workflows/ci.yml`) runs PSScriptAnalyzer with `PSScriptAnalyzerSettings.psd1` and the Pester suite on both Windows PowerShell 5.1 and PowerShell 7, and, in a separate `rust` job, `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, and `cargo test --locked` in `rust/`.

### Rust test conventions

- Run from `rust/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. This machine has no MSVC linker (no Visual Studio Build Tools), so locally add `+stable-x86_64-pc-windows-gnu` to each command; CI uses the default MSVC toolchain. Do not add a `rust-toolchain.toml` that pins GNU.
- Unit tests live in each module (`#[cfg(test)] mod tests`); `tests/cli.rs` runs the built `resik.exe` and always pipes `n` to its standard input, so a child can never be confirmed into real cleanup.
- Filesystem tests use `test_support::TempDir` (a folder under `%TEMP%`, deleted on drop) and `junction` (`mklink /J`, no privileges needed). Tests must never delete real user files; a test that touches a real location (such as `TEMP`) must make deletion impossible, for example with a cutoff time in 1970.
- Tests never start a real tool's clean command: a target that runs one through `cleanup::MeasuredCommand` has a `run: Option<Box<native::Runner>>` field that tests set, passed on as `MeasuredCommand::runner`, and the test runner returns `NativeRun::fake(...)`; this is the Rust form of mocking `Invoke-ResikNativeCommand`, and the measurement around it stays real. Developer targets, which also run their tool during analysis, have a `tools: native::Tools` field instead (`resolve` for PATH lookups, `run` for every command, `runner()` for `MeasuredCommand`); tests build it with `native::testing::fake_tools`, and in test builds an unset `Tools` panics unless `real` is set, which only a test that first points the real tool at a temporary folder may do (`uv.rs`).
- `cmd.exe /c` does not understand the `\"` escapes Rust uses for an argument containing quotes, so tests that run `cmd.exe` pass paths as separate arguments.

## 11. PowerShell Quality Standards

- Use explicit, maintainable PowerShell code.
- Avoid unnecessary global state.
- Keep functions focused and testable.
- Handle native executable arguments safely.
- Capture stdout, stderr, exit codes, and timeouts where appropriate.
- Account for supported PowerShell and Windows differences.
- Avoid undocumented behavior.
- Make encoding and JSON serialization explicit.
- Preserve useful errors without leaking secrets.
- Use PSScriptAnalyzer or suitable static analysis tools when available.

### Project conventions and known pitfalls

- Windows PowerShell 5.1 is the baseline; PowerShell 7 must also work. Keep source files ASCII, because 5.1 misreads UTF-8 files without a BOM.
- `Resik.ps1` runs under `Set-StrictMode -Version 3.0` and `$ErrorActionPreference = 'Stop'`. Code must not read unset variables or missing properties. Use `Get-ResikOptionalProperty` for properties that may be absent.
- `?` is a valid variable-name character, so `"$name?"` reads a variable named `name?`. Write `"${name}?"`.
- Functions that return collections emit their items normally (no leading `,`). Callers wrap the call in `@()` when they need an array. Mixing the two styles produces nested arrays.
- Inside `@( ... )`, each newline-separated `@(...)` row is unrolled into the outer array. Build tables of records with objects or a constructor function instead.
- Raise command-line usage errors as `System.ArgumentException`; `Invoke-ResikCli` reports them without a stack trace. Exit codes: `0` success, `1` a target failed or an unexpected error occurred, `2` invalid or unsupported usage.
- A scriptblock made with `.GetNewClosure()` runs in its own module scope and cannot see `$script:` variables. Capture what it needs in local variables first. For the same reason, source files define no script-level variables; keep constants inside functions.
- Run external tools only through `Invoke-ResikNativeCommand` with a path from `Resolve-ResikExecutable`. Never use `&`, `Start-Process`, or string-built command lines for tools. Prefer `.exe`. Tools that ship only as batch files (Scoop, npm) use `-Extension '.cmd'`; because `cmd.exe` re-parses their arguments, the runner refuses any argument that is not a plain token (`Test-ResikBatchArgument`: no spaces, quotes, or `& | < > ^ % ! ( )`), so never pass paths to them. On timeout or Ctrl+C the runner stops the whole process tree, since a `.cmd` starts further processes.
- A function that returns a one-item array returns the item itself (PowerShell unrolls it), so code that reads JSON arrays through helpers such as `Get-ResikOptionalProperty` must also accept a single string.
- In a Pester `-ParameterFilter`, a parameter the caller did not pass is `$null`, not its default value. Filter on `$Extension -ne '.cmd'` rather than `$Extension -eq '.exe'`.
- Never run the `python.exe` in `%LOCALAPPDATA%\Microsoft\WindowsApps` unless a Store Python is installed (`Test-ResikWindowsAppsPythonStub`); it is a stub that opens the Microsoft Store.
- Nothing may write to the console while a spinner is running; the two would garble the line. Start it after printing, change its text with `Set-ResikSpinnerMessage`, and call `Stop-ResikSpinner` in a `finally` block (it clears the line and restores the cursor, and is safe with `$null` or when called twice), so an error or Ctrl+C never leaves it drawing in the user's session. The spinner's runspace has no Resik functions and no cmdlets: its script (`Get-ResikSpinnerScript`) uses .NET calls only, and it gets an empty session state with `FullLanguage`, which is why it is never started unless Resik itself runs in `FullLanguage`. Its frames are ASCII (`| / - \`) because Windows PowerShell 5.1 consoles often use a code page without Unicode symbols.
- `tests/TestSetup.ps1` redefines `Test-ResikSpinnerSupported` to return `$false`, so tests run in a real console never draw. `Spinner.Tests.ps1` reloads `Spinner.ps1` to test the real functions.
- Tests that start `Resik.ps1` in a child process pipe `n` to its standard input (`Invoke-ResikProcess`), so a child can never be confirmed into real cleanup. Tests that run a real tool's clean command must first assert that the tool points at a `TestDrive` path.
- Factory functions such as `New-ResikTarget` suppress `PSUseShouldProcessForStateChangingFunctions` individually with a justification. Do not disable that rule globally; it must stay active for cleanup code. `PSAvoidUsingWriteHost` is disabled globally because Resik is a console tool.

## 12. Git Workflow

Commit directly to `main`; feature branches and pull requests are not required. Because nothing reviews a change before it lands, the local checks below must pass first, and CI is checked after every push.

1. Inspect the current branch and working tree.
2. Implement one logical feature or fix.
3. Run the Pester suite on both Windows PowerShell 5.1 and PowerShell 7, and PSScriptAnalyzer. For changes in `rust/`, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` (see "Rust test conventions").
4. Inspect `git diff --check`, the full diff, and newly created untracked files.
5. Summarize changes, risks, and validation results.
6. Ask for explicit approval before committing or pushing.
7. After approval, stage only reviewed files.
8. Inspect the staged diff.
9. Commit to `main` with a concise, descriptive message.
10. Push `main` to the configured remote, then check that CI passes and fix any failure promptly.

Do not:

- Commit unrelated user changes.
- Stage secrets or generated local artifacts.
- Force-push or rewrite history without explicit authorization.
- Commit, push, or publish a release before approval.
- Claim a push succeeded unless it actually succeeded.

Prefer small, reviewable changes over large rewrites.

## 13. Releases and Scoop Distribution

Resik is distributed through GitHub Releases and a personal Scoop bucket maintained separately:

```
https://github.com/rendicahya/scoop-bucket
```

The bucket repository contains Scoop manifests, not Resik source code.

Resik's own repository owns its source code, tests, documentation, release artifacts, and release notes.

For releases:

- Use versioned Git tags and GitHub Releases.
- Follow semantic versioning where appropriate.
- Ensure release artifacts are reproducible or their build process is documented.
- Calculate SHA-256 hashes from actual artifacts.
- Never invent download URLs or hashes.
- Document supported Windows and PowerShell versions.
- Test installation, execution, updating, and uninstallation where feasible.
- Keep uninstallation separate from cache cleanup.
- Never clean user caches during installation, updating, or uninstallation.
- Do not modify the Scoop bucket automatically without explicit authorization and verified release information.
- Do not require Git to be installed on end-user machines.

### Release mechanics

Follow `docs/RELEASING.md`. In short:

- The version lives only in `Get-ResikVersion` (`src/Resik/Core/Cli.ps1`). Tag releases as `v<version>`.
- `tools/Build-Release.ps1` writes `dist/resik-<version>.zip` (Git-ignored), with the contents of `src/Resik` (`Resik.ps1` and every subfolder), `LICENSE`, and `README.md` at the archive root. It refuses pre-release versions and existing archives.
- Zip archives embed timestamps, so builds are not byte-for-byte reproducible. Put into the manifest the SHA-256 of the asset downloaded from the published GitHub Release, never the hash of a local rebuild.
- Users add the bucket as `personal`. The manifest is `bucket/resik.json` and exposes the command with `"bin": [["Resik.ps1", "resik"]]`. Scoop then creates a `.ps1` shim (runs Resik in-process) and a `.cmd` shim (runs `powershell -File`), so option parsing must work both ways.
- Test a manifest with `scoop install .\bucket\resik.json` before it is merged into the bucket.

## 14. Documentation

Keep documentation aligned with implemented behavior.

Document:

- Supported Windows and PowerShell versions.
- Installation and removal.
- Available cleanup targets and their risks.
- Interactive and non-interactive usage.
- Dry-run behavior and limitations.
- Reporting.
- Known limitations.
- Development setup and tests.
- Release and Scoop distribution procedures.

Do not describe a target as supported until its implementation and safety checks exist.

## 15. Incremental Implementation Strategy

Recommended order:

1. Inspect the repository and establish the baseline.
2. Implement the CLI foundation and target/result models.
3. Implement safe analysis and dry-run behavior.
4. Implement interactive selection.
5. Implement JSON reporting.
6. Add a small number of well-understood cleanup targets.
7. Add tests and CI.
8. Add developer-tool targets one at a time.
9. Validate installation and release packaging.
10. Expand documentation as features become available.

Prioritize safety, testability, and verifiable behavior over the number of supported tools.

Do not implement every target in one massive change.

## 16. How to Work on Tasks

At the start of a task:

- Inspect the repository, Git status, relevant source code, tests, and documentation.
- Identify the smallest coherent change.
- Briefly explain important assumptions and safety implications.

During implementation:

- Preserve existing behavior unless an intentional change is required.
- Follow the architecture and safety model.
- Add or update tests for changed behavior.
- Avoid unrelated refactoring.

Before finishing:

- Run relevant available tests and checks.
- Review changed and newly created files.
- Run `git diff --check`.
- Report what was implemented, what was tested, failures, and remaining work.
- Show relevant Git commands when appropriate.
- Do not commit, push, or publish a release without explicit approval.

When requirements are ambiguous, choose the safer behavior and document the limitation. Ask questions only when an essential decision cannot be resolved safely from the repository or authoritative documentation.
