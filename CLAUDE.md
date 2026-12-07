# CLAUDE.md — Resik

## 1. Project Overview

Resik is a native Windows cleanup utility that helps users analyze and reclaim disk space from Windows and developer-tool caches.

- **Application:** Resik
- **CLI command:** `resik`
- **Platform:** 64-bit Windows 10 and Windows 11
- **Implementation:** Rust (`rust/`, a single `resik.exe`, no crate dependencies)
- **Runtime dependencies:** Windows only; no required Python, Node.js, PowerShell module, or third-party runtime.
- **Distribution:** GitHub Releases and a personal Scoop bucket.
- **Development workflow:** direct commits to `main` (see section 12).
- **PowerShell version (archived):** releases up to 0.17.0 were a PowerShell script. It is archived on the `powershell` branch, frozen, and no longer developed or tested. Do not change that branch or bring PowerShell sources back to `main` without the owner's approval. The Rust version reached parity with it before it was archived.

Resik prioritizes safety, transparency, predictable behavior, and user control over aggressive cleanup.

The application has two primary categories:

1. **Windows Cleanup**
2. **Developer Cleanup**

Do not turn Resik into a registry cleaner, antivirus, general system optimizer, application uninstaller, or performance-tweaking utility.

## 2. Core Engineering Principles

- Use native Windows capabilities.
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
- Avoid unnecessary dependencies and abstractions. Adding a crate dependency needs the owner's approval.
- Preserve user data and existing repository work.

## 3. Architecture

Adapt the existing repository instead of restructuring it unnecessarily.

```
resik/
├── rust/
│   ├── Cargo.toml
│   ├── src/
│   │   ├── main.rs, cli.rs, args.rs, ...
│   │   └── targets/
│   └── tests/
├── tools/
│   └── Build-Release.ps1
├── docs/
├── .github/
│   └── workflows/
├── README.md
├── LICENSE
└── CLAUDE.md
```

### Current layout

`rust/` is a Cargo binary crate (`resik`, edition 2024). It was ported module by module from the PowerShell version, so module and target headers name the PowerShell file they came from (now on the `powershell` branch); comments that call a Rust item the form of a PowerShell function refer to that branch.

- No dependencies. The few Win32 calls (known folders, free space, drives, console width, height, cursor, colors, and input mode, reading console input, elevation check, user SID, emptying the Recycle Bin, HKLM registry access, process snapshot/path/session/terminate, Ctrl+C handler, file version information) are declared in `src/win.rs` with `#[link]`, so it builds with both the MSVC and the GNU toolchain; only libraries the GNU toolchain ships import libraries for can be linked (version.dll is not one, so `win::file_version` loads it from System32 with `LoadLibraryExW`). Add new Win32 calls there.
- Modules: `main.rs` (entry; a panic hook that prints nothing, because a target's panic becomes its Failed result), `cli.rs` (help, version, orchestration, exit codes; output through the `Host` trait in `console.rs`, so tests use `TestHost`; `interactive_run` is the picker flow), `picker.rs` (the picker and its numbered fallback: `new_state`, `apply`, and `format_screen` are pure; `show` draws through the `Screen` trait, `ConsoleScreen` is the real console (mouse input through `ReadConsoleInputW`, Quick Edit off, cursor hidden, colors through `SetConsoleTextAttribute`; dropping it or Ctrl+C restores the console), and tests use `picker::testing::FakeScreen` through `TestHost::screen` and `TestHost::picker_mode`), `spinner.rs` (a drawing thread; `Spinner::start` draws only when standard output is a console, never in test builds, where `spinner::testing::record` captures its messages; dropping it or Ctrl+C clears the line and restores the cursor; `cli::analyze_with_spinner` names every target being analyzed, and the measured cleanup helpers in `cleanup.rs` start it while measuring and while the clean command runs), `args.rs` (`OPTION_SPECS`, the single source of truth for options), `selection.rs` (`--all`/`--only`), `model.rs` (`Target` trait, `TargetMeta`, `TargetResult`, `CleanOutcome`, and the test-only `FakeTarget`), `analysis.rs` (runs `detect`/`analyze` on 4 threads, isolates errors and panics, keeps target order), `filesystem.rs` (protected paths, `path_safety_issue`, `expand_configured_path`, measurement, `is_real_folder`), `deletion.rs` (`remove_directory_tree` and `remove_directory_content` without following links, aged files, empty folders), `native.rs` (`resolve_executable`, `run`, the batch-argument check, process-tree stop on timeout and Ctrl+C, `tool_working_directory`), `process.rs` (closing a running app before its files are deleted: `AppSpec` with process names, optional path patterns, an optional lock file (Chromium's `User Data\lockfile`, which finds it wherever it is installed), and children; `AppControl::close_for_cleanup` asks, always, even after "accept all", never with `--force` or without a terminal, then stops only processes in the current session; match by path whenever a process name is ambiguous, such as Playwright's `chrome.exe` or the Claude Code CLI's `claude.exe`; `console::confirm` asks a yes/no question), `cleanup.rs` (`MeasuredCommand`, `measured_deletion`, `measured_folder_set_deletion`, `measured_aged_deletion`, `join_outcomes`, `clean_target`), `report.rs` (the console reports), `json.rs` (reads tool JSON output, keeping object members in order; `json::first_object`), `xml.rs` (a small well-formedness-checking XML reader for configuration files such as `chocolatey.config` and Maven's `settings.xml`; DTDs are refused), `catalog.rs` (registered targets, in display order), `targets/` (one module per target or target family; `targets/mod.rs` has shared helpers: `tool_line`, `tool_clean`, and `measured_analysis` for tools that print a cache path and have a clean command, and `Env` for environment variables), `util.rs`, `test_support.rs`.
- Reports: `report::analysis_group` sorts results into Ready, ReportOnly, Skipped, Problem, and NotFound (a `Skipped` result whose message starts with `Not detected:`); the report and the picker both use it, so keep that message prefix for missing tools. Both leave NotFound targets out; with `--only` the report names them on one line. `format_cleanup_summary` groups cleanup results the same way (Cleaned, Partly cleaned, Failed, Not cleaned) and drops details of successful targets that only repeat the command or folder already printed (`is_routine_detail`). Reports take a width (0 when output is redirected, so logs keep every detail), shorten the user profile to `~`, and use plain words instead of internal status names.
- Picker: rows show the target's name, never its ID (the owner wants it readable for non-technical users); under a group heading the name drops the group's name (`display_name`). A target that cannot be selected says why: `needs admin` (its description contains "Needs administrator rights", which every target gated on administrator rights must keep), `clean manually` (other report-only targets), `analysis failed`, or `skipped`. Targets with the same `group` (each browser's parts, and `edge-profile` with Edge; Chocolatey's targets) are drawn under a heading row; toggling a heading selects its parts except `explicit_only` ones, or clears them. The screen is never taller than the window minus one line, because drawing past the bottom scrolls the window and breaks the redraw in place: when the rows do not fit, only the rows from the top offset are drawn, the cursor stays among them, and the lines above and below the list say how many are hidden.
- Arguments: an exe gets its arguments from Windows, so `--only uv,pip` arrives as one argument from cmd, PowerShell 5.1, and PowerShell 7 alike (checked by hand); `tests/cli.rs` checks the three value forms end to end.
- The crate has no blanket `dead_code` allowance: an item only tests use is `#[cfg(test)]`, and `Status::Unknown` and `TargetMeta::category`, which the documented model requires but nothing reads yet, carry their own `#[allow(dead_code)]`.
- `tools/Build-Release.ps1`: builds the release archive. `docs/RELEASING.md`: the release and Scoop procedure.

### Targets

A target implements `Target`: `detect` and `analyze` are read-only, may run on several threads at once, and must not print; `can_clean` false means analysis-only; `clean` must re-resolve and re-validate what it removes rather than trust the earlier analysis, and returns a `CleanOutcome` (status, details, measured bytes, free-space change). Register it in `catalog.rs` (the help text lists the catalog) and add its notes to the help text and the README. Each target file's header states the commands used and the version or documentation they were verified against.

The uv target shows the pattern for tool-managed caches: ask the tool for its cache location, validate it with `path_safety_issue` plus a tool-specific marker (uv's `CACHEDIR.TAG`), then pass the validated path back to the tool's own clean command (`--cache-dir`), so the tool cleans exactly what was checked. Run the clean command through `cleanup::MeasuredCommand`, which measures the given folders and free space before and after and classifies the result. Tools that read project files from the current folder (pnpm, Yarn, Bun, Deno, Dart, Go) run in `native::tool_working_directory()`, the user profile folder. When a command removes an amount that cannot be predicted (`pnpm store prune`), report the size in the details and leave the estimate empty. Measure only what the command actually removes (pip: `http`, `http-v2`, `wheels`; npm: `_cacache`). When a tool reports neither a location nor a size (Chocolatey), leave the estimate and measurements empty rather than guessing a path. When a tool has a JSON preview, prefer it over parsing text (`conda clean --dry-run --json`, `hf cache prune --dry-run --format json`); hf's default output changes when it thinks an AI agent runs it, so always pass `--format json`. Paths read from environment variables or configuration files go through `expand_configured_path` and then `path_safety_issue`.

A target without a documented, safe cleanup command (Gradle, Maven, JetBrains) is analysis-only: `can_clean` is false, its analysis reports the size and says how to clean it by hand, and the report leaves it out of the reclaimable total. When Resik must delete files itself, use `deletion::remove_directory_tree`, which requires a scope folder that the path must be strictly inside, removes links without entering them, and reports items it could not delete; to empty a folder but keep it, use `remove_directory_content`, which applies the same rules to each matching item. Targets that delete user data (`scoop-persist`, `jetbrains-leftovers`, `edge-profile`) are High risk and `explicit_only` (never chosen by `--all` or "select all"), and ask about each folder only when the clean context can prompt; `--force` never answers those questions.

Target notes (behavior to preserve; the README documents it for users):

- **Windows:** `recycle-bin` calls `SHEmptyRecycleBinW` with the flags PowerShell's `Clear-RecycleBin -Force` used (High, `explicit_only`; measures only `$`-prefixed items in the user's own `<drive>:\$Recycle.Bin\<SID>` folders). `directx-shaders` (`%LOCALAPPDATA%\D3DSCache`) and `thumbnails` (only `thumbcache_*.db`) are emptied by Resik with `measured_deletion`, files in use reported as `PartialSuccess`. `screenshots` is user files (High, `explicit_only`; the folder from `FOLDERID_Screenshots`; only image files directly inside it; `can_clean` false inside OneDrive). `windows-update` runs System32's `Dism.exe /Online /Cleanup-Image /StartComponentCleanup`, never `/ResetBase`, is listed first in its section (`list_first`) although its size is unknown, and like `windows-logs` has `can_clean` false without administrator rights while `clean` checks again. `delivery-optimization` runs the DeliveryOptimization module's cmdlets (`Get-DeliveryOptimizationStatus`, `Delete-DeliveryOptimizationCache -Force`, never `-IncludePinnedFiles`) in System32's `powershell.exe` with fixed `-Command` scripts, because they are Windows' only interface besides WMI (the module loads even under the Restricted execution policy); nothing is deleted while a file is downloading. `defender`, `error-reports`, `memory-dumps`, `windows-setup-files`, and `windows-old` run Disk Cleanup items (`targets/disk_cleanup.rs`): `cleanmgr.exe /sagerun:<n>` with a slot from 6100 to 6199 that no `VolumeCaches` key has, `StateFlags<n>` = 2 on the item and 0 on every other item, each written value removed afterwards; they measure the items' real folders inside the target's root plus listed paths, or nothing (`windows-setup-files`: the result is the free-space change), never delete files themselves, and need administrator rights. `windows-old` is High and `explicit_only`. `crash-dumps` deletes `*.dmp` directly in `%LOCALAPPDATA%\CrashDumps` without administrator rights. `temp-files` deletes files created and last written more than 7 days ago in `TEMP` (named `Temp` or `Tmp`), plus `%WINDIR%\Temp` only as administrator, and prunes old empty subfolders; `windows-logs` deletes `CBS\CbsPersist_*` older than a day and `DISM\*.log`/`*.bak` and `WindowsUpdate\*.etl` older than 7 days, nothing else in `%WINDIR%\Logs`. `ie-cache` empties only the 8-character WinINet folders in `INetCache\IE` and `INetCache\Low\IE` (`RunDll32 InetCpl.cpl,ClearMyTracksByProcess` is undocumented, so it is not used). `nvidia-shaders` empties `DXCache`/`GLCache` in `%LOCALAPPDATA%\NVIDIA` and `LocalLow\NVIDIA` and closes no app.
- **Browsers and apps** (`targets/chromium.rs`, `targets/app_cache.rs`): browsers (`edge` (category Windows), `chrome`, `brave`, `comet`, `vivaldi`) get one target per part (`<browser>-cache`, `-code-cache`, `-gpu-cache`, and `-service-workers`, which is Medium and `explicit_only` because it removes service worker registrations and site push subscriptions), searched in every profile (a folder with `Preferences`); Electron/CEF apps (`claude-desktop`, `clickup`, `vscode` with `CachedData` and `CachedExtensionVSIXs`, `play-games`) get one `<app>-cache` target. `firefox-cache`, `zotero-cache` (`cache2`, `startupCache` per profile), and `netbeans-cache` (version folders; closing NetBeans also stops its launcher's child `java.exe`) share `AppFolderTarget`; Firefox is matched by install-folder patterns because Playwright's Firefox is also `firefox.exe`. Service worker storage, IndexedDB, Local Storage, cookies, and history are never part of a cache target. `edge-profile` deletes all of `%LOCALAPPDATA%\Microsoft\Edge\User Data` after one confirmation, then asks to close a running Edge (see section 4.1).
- **Developer tools:** `pip`, `poetry`, `pnpm`, `yarn` (Yarn 1 only), `go-build`, `go-modules`, `deno`, `dart`, `composer`, `conda`, and `nuget` were verified against documentation (and source) only, because the tools were not installed. `node-gyp` deletes the version-named folders in its devdir (`npm_config_devdir`, else `%LOCALAPPDATA%\node-gyp\Cache`) like `node-gyp remove`. `deno` (`denoDir` from `deno info --json`, then `deno clean`) and `dart` (`dart pub cache clean --force`; `PUB_CACHE` or `%LOCALAPPDATA%\Pub\Cache`, falling back to Flutter's `dart.bat`) are Medium. `torch-inductor` and `triton` have no cleanup command, so Resik empties the default cache folders; a folder moved by `TORCHINDUCTOR_CACHE_DIR` or `TRITON_CACHE_DIR` is report-only. `choco-downloads` (no administrator rights; a `cacheLocation` in `chocolatey.config` makes it report-only), `choco-logs`, `choco-leftovers` (Medium: `lib-bad`, `lib-bkp`, `.chocolatey` records of package versions not in `choco list`, Chocolatey's own `*.old` files), `choco-shims` (shims whose program is gone, found with `--shimgen-help`, run only on files whose version information marks them as Chocolatey shims), and `choco-installers` (Medium, `explicit_only`: installers named in `chocolateyInstall.ps1`) are grouped with `choco`; all but `choco-downloads` need administrator rights, all are skipped while `choco.exe` runs, and files Chocolatey uses later (`.ignore`, `<name>.zip.txt`, `.nupkg`, `chocolatey.config.backup`) are never deleted. `nuget-legacy` deletes the `*.nupkg` files in `%LOCALAPPDATA%\NuGet\Cache`, which only NuGet 3.5 and earlier used. `jetbrains-leftovers` deletes whole IDE version folders, asking per version and closing a running IDE only after asking. WinGet is unsupported because it has no cache-cleaning command.

Targets that need to be faked in tests take their dependencies as fields that are `None` in production and set by tests (see "Rust test conventions").

### Module responsibilities

- **Core** (`cli`, `args`, `selection`, `model`, `analysis`, `catalog`, `filesystem`, `deletion`, `native`, `process`, `cleanup`, `win`): target registration, orchestration, path validation, shared result models, and error handling.
- **Targets** (`targets/`): Windows, app, and developer-tool targets.
- **Reporting** (`report`): console summaries.
- **UI** (`picker`, `spinner`, `console`): interactive target selection and terminal presentation.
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

Use the `Target` trait and the shared helpers. Do not introduce an elaborate plugin framework without a real need.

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
```

### Options

- `-h`, `--help`: Show usage and supported options.
- `-v`, `--version`: Show the application version.
- `-n`, `--dry-run`: Analyze selected targets without performing cleanup.
- `-a`, `--all`: Select all supported, eligible cleanup targets.
- `-o`, `--only <ids>`: Select specific target IDs.
- `--non-interactive`: Disable interactive prompts and require explicit selection where needed.
- `-f`, `--force`: Bypass only explicitly documented confirmation prompts. Never bypass safety checks.

Value options accept `--only uv,pip`, `--only=uv,pip`, and `-o uv,pip`. Short options cannot be bundled (`-na` is an error). Single-dash long forms such as `-dryrun` and differently cased forms such as `--Help` are rejected with a suggestion of the correct spelling.

`args::OPTION_SPECS` is the single source of truth for option names; the help text is built from it. Do not add `--` as an end-of-options marker: the PowerShell version could not support it, and nothing needs it.

Validate incompatible arguments and unknown target IDs. Display actionable errors instead of silently ignoring invalid input.

### Cleanup confirmation

Without `--dry-run`, Resik analyzes the selected targets, prints the cleanup plan (`report::format_cleanup_plan`: one row per target with name, estimate, and risk, no ID, a long name shortened to fit the window; only High-risk targets repeat their description, since the analysis report above already gave the details), and asks `Clean these targets?` (`y` or `yes` is Yes, `a` or `all` is All, anything else No). That is the only prompt `--force` skips. `a` (accept all) also sets accept-all in the `CleanContext` (only when it can prompt), so targets that ask about each folder (`scoop-persist`, `jetbrains-leftovers`) print each one instead of asking; `--force` never sets it. With `--non-interactive`, or when input is redirected, cleanup without `--force` exits `2` before anything is cleaned. Only targets whose analysis returned `AnalysisOnly` and that can clean are cleaned. A declined prompt exits `0`; a `Failed` or `PartialSuccess` cleanup exits `1`.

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

Any step that can take more than a moment (analysis, measuring a cache, waiting for a tool's clean command) shows a spinner with a message naming the current step and its elapsed seconds. It is shown only when standard output is a console with a readable window width; otherwise `Spinner::start` returns a spinner that draws nothing, so redirected output and logs never contain spinner frames. Nothing may print while a spinner runs (the two would garble the line), and its frames are ASCII (`| / - \`). The spinner never replaces the plain lines that say what is happening (`Analyzing targets...`, `Running: <command>`); those still appear in logs.

### Interactive picker flow

Without `--all` or `--only` (for example bare `resik`, `resik --dry-run`, or `resik --force`), Resik analyzes every target and opens the picker (`cli::interactive_run`). Only targets whose analysis returned `AnalysisOnly` and that can clean can be selected; others are shown as `[-]` with the reason. Nothing is preselected. `Host::picker_mode` chooses `Keys` (the full picker, in a console), `Numbered` (typed numbers, when output is redirected or input is not a console), or `None` (redirected input), in which case Resik exits `2` before analyzing. A picked selection still goes through the cleanup confirmation below. `--non-interactive` without a selection is a usage error.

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

Resik has no JSON reports: the owner removed the planned `--report-path` option. Do not add a report file option without the owner's approval.

## 10. Testing Requirements

Use `cargo test` for development tests. Tests are not part of the released executable.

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

- Run from `rust/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. This machine has no MSVC linker (no Visual Studio Build Tools), so locally add `+stable-x86_64-pc-windows-gnu` to each command; CI (`.github/workflows/ci.yml`) runs the same checks with `--locked` on the default MSVC toolchain. Do not add a `rust-toolchain.toml` that pins GNU.
- Unit tests live in each module (`#[cfg(test)] mod tests`); `tests/cli.rs` runs the built `resik.exe` and always pipes `n` to its standard input, so a child can never be confirmed into real cleanup.
- Assert exact messages where a partial match could hide a missing value.
- `cli::tests::examples_use_real_options` checks that every `resik ...` example in the help text, `README.md`, and `docs/RELEASING.md` uses only real options. Keep examples on lines that start with `resik`.
- Filesystem tests use `test_support::TempDir` (a folder under `%TEMP%`, deleted on drop) and `junction` (`mklink /J`, no privileges needed). Tests must never delete real user files; a test that touches a real location (such as `TEMP`) must make deletion impossible, for example with a cutoff time in 1970.
- Where a target depends on a path, a check, or the system (the local app data folder, administrator rights, the protected paths), it has an `Option` field that is `None` in production and set by its tests (see `targets/temp_files.rs`).
- Tests never start a real tool's clean command: a target that runs one through `cleanup::MeasuredCommand` has a `run: Option<Box<native::Runner>>` field that tests set, passed on as `MeasuredCommand::runner`, and the test runner returns `NativeRun::fake(...)`; the measurement around it stays real. Developer targets, which also run their tool during analysis, have a `tools: native::Tools` field instead (`resolve` for PATH lookups, `run` for every command, `runner()` for `MeasuredCommand`); tests build it with `native::testing::fake_tools`, and in test builds an unset `Tools` panics unless `real` is set, which only a test that first points the real tool at a temporary folder may do (`uv.rs`). `native::note_working_directory` records the working directory of a faked run, so tests check that project-aware tools run in the user profile with `native::testing::working_directories`.
- Targets that read environment variables take a `targets::Env`, which tests fill with `Env::fake`, so the real environment is never changed.
- A target that asks questions or closes apps has an `apps: AppControl` field: tests set it from `process::testing::FakeApps`, and in test builds an unset `AppControl` panics instead of touching real processes or the console, while `win::terminate_process` never stops anything.
- Disk Cleanup targets take a `VolumeCaches` (tests use `FakeCaches`) and a runner; `RegistryKey::set_dword`/`delete_value` in `win.rs` always fail in test builds, so tests can never write the registry.
- The spinner never draws in test builds; `spinner::testing::record` captures its messages.
- `cmd.exe /c` does not understand the `\"` escapes Rust uses for an argument containing quotes, so tests that run `cmd.exe` pass paths as separate arguments.
- `tools/Build-Release.ps1` has no automated test; after changing it, run it with `-OutputDirectory` pointing at a temporary folder and check the archive.

## 11. Code Quality Standards

- Use explicit, maintainable Rust code; keep functions focused and testable.
- Avoid unnecessary global state; pass dependencies in (targets get theirs as fields, the CLI gets a `Host`).
- Handle native executable arguments safely; capture stdout, stderr, exit codes, and timeouts.
- Avoid undocumented behavior.
- Preserve useful errors without leaking secrets.
- Keep `cargo clippy --all-targets -- -D warnings` clean.

### Project conventions and known pitfalls

- Keep source files ASCII with LF line endings.
- Exit codes: `0` success, `1` a target failed or an unexpected error occurred, `2` invalid or unsupported usage.
- `detect` and `analyze` run on several threads and must not print or depend on state set elsewhere.
- Run external tools only through `native::run` with a path from `native::resolve_executable` (or a target's `Tools`). Never build command lines from strings. Prefer `.exe`. Tools that ship only as batch files (Scoop, npm) are run through `cmd.exe`, which re-parses their arguments, so the runner refuses any argument that is not a plain token (no spaces, quotes, or `& | < > ^ % ! ( )`); never pass paths to them. On timeout or Ctrl+C the runner stops the whole process tree, since a `.cmd` starts further processes.
- Never run the `python.exe` in `%LOCALAPPDATA%\Microsoft\WindowsApps` unless a Store Python is installed; it is a stub that opens the Microsoft Store.
- A `Spinner` stops when dropped, so an error or Ctrl+C never leaves it drawing; print before starting it, and change its text instead of printing while it runs.
- `tools/Build-Release.ps1` is the one PowerShell script left. It must work in Windows PowerShell 5.1 and PowerShell 7, under `Set-StrictMode -Version 3.0`, and stay ASCII.

## 12. Git Workflow

Commit directly to `main`; feature branches and pull requests are not required. Because nothing reviews a change before it lands, the local checks below must pass first, and CI is checked after every push.

1. Inspect the current branch and working tree.
2. Implement one logical feature or fix.
3. Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` in `rust/` (see "Test conventions").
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
- Document supported Windows versions.
- Test installation, execution, updating, and uninstallation where feasible.
- Keep uninstallation separate from cache cleanup.
- Never clean user caches during installation, updating, or uninstallation.
- Do not modify the Scoop bucket automatically without explicit authorization and verified release information.
- Do not require Git to be installed on end-user machines.

### Release mechanics

Follow `docs/RELEASING.md`. In short:

- The version lives only in `version` in `rust/Cargo.toml` (`resik --version` reads it through `CARGO_PKG_VERSION`). Tag releases as `v<version>`. 0.17.0 was the last PowerShell release; the Rust port starts at 1.0.0.
- `tools/Build-Release.ps1` runs `cargo build --release --locked` (`-Toolchain` picks a rustup toolchain, such as GNU on this machine), checks that the exe reports the version, and writes `dist/resik-<version>.zip` (Git-ignored) with `resik.exe`, `LICENSE`, and `README.md` at the archive root. It refuses pre-release versions and existing archives.
- Builds are not byte-for-byte reproducible. Put into the manifest the SHA-256 of the asset downloaded from the published GitHub Release, never the hash of a local rebuild.
- Users add the bucket as `personal`. The manifest is `bucket/resik.json`; for `resik.exe` releases it exposes the command with `"bin": "resik.exe"` (the PowerShell releases used `[["Resik.ps1", "resik"]]`). Changing it is a bucket change and needs explicit authorization.
- Test a manifest with `scoop install .\bucket\resik.json` before it is merged into the bucket.

## 14. Documentation

Keep documentation aligned with implemented behavior.

Document:

- Supported Windows versions.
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
5. Add a small number of well-understood cleanup targets.
6. Add tests and CI.
7. Add developer-tool targets one at a time.
8. Validate installation and release packaging.
9. Expand documentation as features become available.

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
