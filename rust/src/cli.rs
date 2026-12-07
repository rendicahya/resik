//! Command-line handling.
//!
//! Exit codes:
//!   0  Success (including --help and --version).
//!   1  One or more targets failed, or an unexpected error occurred.
//!   2  Invalid or unsupported command-line usage.

use crate::args::{self, OPTION_SPECS, Options};
use crate::console::{CleanupAnswer, Host, parse_cleanup_answer};
use crate::model::{CleanContext, Status, Target, TargetResult};
use crate::picker::PickerMode;
use crate::report::{self, AnalysisGroup};
use crate::util::pad_right;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn help_text(targets: &[Box<dyn Target>]) -> String {
    let option_lines: Vec<String> = OPTION_SPECS
        .iter()
        .map(|o| {
            let mut names =
                if o.short.is_empty() { format!("    {}", o.long) } else { format!("{}, {}", o.short, o.long) };
            if !o.value_name.is_empty() {
                names.push(' ');
                names.push_str(o.value_name);
            }
            format!("  {}{}", pad_right(&names, 26), o.description)
        })
        .collect();
    // The ID column fits the longest ID, so a long one never runs into its name.
    let id_width = targets.iter().map(|t| t.meta().id.len()).max().unwrap_or(0) + 2;
    let target_lines: Vec<String> =
        targets.iter().map(|t| format!("  {}{}", pad_right(&t.meta().id, id_width), t.meta().name)).collect();

    format!(
        "Resik {VERSION} - safe cleanup for Windows and developer-tool caches.

Usage:
  resik
  resik --dry-run
  resik --dry-run --all
  resik --only <id>[,<id>...]
  resik --non-interactive --force --only <id>[,<id>...]

Without --all or --only, Resik analyzes every target and shows a list to pick
from: Up/Down move, Space or a click selects, A selects all, N selects none,
Enter confirms, Q or Esc cancels. The parts of a browser or of Chocolatey are
listed under its name, which selects them all at once.

Options:
{}

Targets:
{}

Before cleaning, Resik shows what will be removed and asks
\"Clean these targets?\". Answer y to clean, or a (accept all) to clean and
also say yes to every later question about a folder, IDE version, or reset.
--force skips only the first question. With --non-interactive, or when
input is redirected, cleanup requires --force.

recycle-bin, screenshots, windows-old, edge-profile, scoop-persist, and
jetbrains-leftovers delete files that cannot be recovered and are never chosen
by --all or by \"select all\"; neither are the *-service-workers browser parts
and choco-installers.
edge-profile,
scoop-persist, and jetbrains-leftovers ask before deleting, even with --force
(unless you answered a), and remove nothing without a terminal.
Browser, app, and IDE targets ask to close the browser or app when it is
running, even after a; without a terminal they are skipped.
windows-update, windows-logs, defender, error-reports, memory-dumps,
windows-setup-files, windows-old, and the choco targets except choco and
choco-downloads need administrator rights, and temp-files and choco-downloads
include %WINDIR%\\Temp only with them; Resik never elevates itself.",
        option_lines.join("\n"),
        target_lines.join("\n")
    )
}

/// Runs Resik with raw command-line arguments and returns an exit code.
/// `targets` is injected so the CLI can be tested against fake targets.
pub fn run(arguments: &[String], targets: &[Box<dyn Target>], host: &mut dyn Host) -> i32 {
    let options = match args::parse(arguments) {
        Ok(options) => options,
        Err(error) => {
            host.write_error(&error.0);
            return 2;
        }
    };

    if options.help {
        host.write_line(&help_text(targets));
        return 0;
    }
    if options.version {
        host.write_line(&format!("resik {VERSION}"));
        return 0;
    }

    let has_only = options.only.is_some();
    if !options.all && !has_only {
        if options.non_interactive {
            host.write_error("--non-interactive requires --all or --only <id>[,<id>...].");
            return 2;
        }
        return interactive_run(host, targets, &options);
    }

    let indexes = match crate::selection::resolve(targets, options.all, options.only.as_deref()) {
        Ok(indexes) => indexes,
        Err(error) => {
            host.write_error(&error.0);
            return 2;
        }
    };
    let selected: Vec<&dyn Target> = indexes.iter().map(|&i| targets[i].as_ref()).collect();
    if selected.is_empty() {
        host.write_line("No cleanup targets are registered yet.");
        return 0;
    }

    host.write_line(if options.dry_run {
        "Dry run: analyzing selected targets. Nothing will be modified."
    } else {
        "Analyzing selected targets..."
    });
    let analysis = analyze_with_spinner(&selected);
    host.write_line("");
    // Tools that are not installed are named only when the user asked for them.
    for line in report::format_summary(&analysis, &selected, host.report_width(), has_only) {
        host.write_line(&line);
    }
    write_drive_space(host, "Free space:");
    let analysis_failed = analysis.iter().any(|r| r.status == Status::Failed);

    if options.dry_run {
        write_dry_run_hint(host, &analysis, &selected);
        return if analysis_failed { 1 } else { 0 };
    }
    cleanup_step(host, &selected, &analysis, &options, analysis_failed)
}

/// Invoke-ResikAnalysisWithSpinner: analyzes the targets while a spinner
/// names the ones being analyzed.
fn analyze_with_spinner(targets: &[&dyn Target]) -> Vec<crate::model::TargetResult> {
    let spinner = crate::spinner::Spinner::start("Analyzing targets");
    crate::analysis::analyze_all(targets, &|message| spinner.set_message(message))
}

/// Analyzes every target, lets the user pick some, then analyzes (dry run)
/// or confirms and cleans the picked ones.
fn interactive_run(host: &mut dyn Host, targets: &[Box<dyn Target>], options: &Options) -> i32 {
    let mode = host.picker_mode();
    if mode == PickerMode::None {
        host.write_error(
            "Interactive selection needs a terminal. Use --all or --only <id>[,<id>...]. See: resik --help",
        );
        return 2;
    }
    if targets.is_empty() {
        host.write_line("No cleanup targets are registered yet.");
        return 0;
    }

    let all: Vec<&dyn Target> = targets.iter().map(|t| t.as_ref()).collect();
    host.write_line("Analyzing targets...");
    let analysis = analyze_with_spinner(&all);
    host.write_line("");
    let choice = crate::picker::select(&all, &analysis, mode, options.dry_run, host);
    host.write_line("");
    if choice.cancelled {
        host.write_line("Cancelled. Nothing was changed.");
        return 0;
    }
    let selected = choice.targets;
    if selected.is_empty() {
        host.write_line("Nothing selected. Nothing was changed.");
        return 0;
    }

    let selected_analysis: Vec<TargetResult> =
        analysis.into_iter().filter(|r| selected.iter().any(|t| t.meta().id == r.target_id)).collect();
    if options.dry_run {
        host.write_line("Dry run: nothing will be modified.");
        host.write_line("");
        for line in report::format_summary(&selected_analysis, &selected, host.report_width(), false) {
            host.write_line(&line);
        }
        write_drive_space(host, "Free space:");
        write_dry_run_hint(host, &selected_analysis, &selected);
        return 0;
    }
    cleanup_step(host, &selected, &selected_analysis, options, false)
}

/// Prints the free space of each fixed drive after a blank line.
fn write_drive_space(host: &mut dyn Host, title: &str) {
    let lines = report::format_drive_space(&host.drive_space(), title);
    if lines.is_empty() {
        return;
    }
    host.write_line("");
    for line in lines {
        host.write_line(&line);
    }
}

/// Tells the user how to clean what a dry run found.
fn write_dry_run_hint(host: &mut dyn Host, analysis: &[TargetResult], targets: &[&dyn Target]) {
    let ready: Vec<&str> = analysis
        .iter()
        .filter(|r| report::analysis_group(r, report::find_target(targets, &r.target_id)) == AnalysisGroup::Ready)
        .map(|r| r.target_id.as_str())
        .collect();
    if ready.is_empty() {
        return;
    }
    host.write_line("");
    host.write_line(&format!("To clean, run: resik --only {}", ready.join(",")));
}

/// Confirms and runs cleanup for the targets whose analysis succeeded.
fn cleanup_step(
    host: &mut dyn Host,
    targets: &[&dyn Target],
    analysis: &[TargetResult],
    options: &Options,
    analysis_failed: bool,
) -> i32 {
    let eligible: Vec<&dyn Target> = targets
        .iter()
        .copied()
        .filter(|t| {
            t.can_clean() && analysis.iter().any(|r| r.target_id == t.meta().id && r.status == Status::AnalysisOnly)
        })
        .collect();

    host.write_line("");
    if eligible.is_empty() {
        host.write_line("Nothing to clean.");
        return if analysis_failed { 1 } else { 0 };
    }

    for line in report::format_cleanup_plan(&eligible, analysis, host.report_width()) {
        host.write_line(&line);
    }
    host.write_line("");

    // The only confirmation prompt in Resik; --force skips it. Answering "a"
    // (accept all) also answers yes to the questions some targets ask about
    // each folder; --force never answers those.
    let mut accept_all = false;
    if !options.force {
        if options.non_interactive || !host.interactive_input() {
            host.write_error("Cleanup needs confirmation. Add --force to confirm without a prompt, or use --dry-run.");
            return 2;
        }
        let answer = host.read_line("Clean these targets? [y/N, a = yes to all]");
        match parse_cleanup_answer(answer.as_deref()) {
            CleanupAnswer::No => {
                host.write_line("Cancelled. Nothing was changed.");
                return 0;
            }
            CleanupAnswer::All => accept_all = true,
            CleanupAnswer::Yes => {}
        }
    }

    let can_prompt = !options.non_interactive && host.interactive_input();
    let context = CleanContext { can_prompt, accept_all: accept_all && can_prompt };
    let results: Vec<TargetResult> = eligible
        .iter()
        .map(|t| {
            let estimate = analysis.iter().find(|r| r.target_id == t.meta().id).and_then(|r| r.estimated_bytes);
            crate::cleanup::clean_target(*t, estimate, context)
        })
        .collect();

    host.write_line("");
    for line in report::format_cleanup_summary(&results, &eligible, host.report_width()) {
        host.write_line(&line);
    }
    write_drive_space(host, "Free space now:");

    if analysis_failed || results.iter().any(|r| matches!(r.status, Status::Failed | Status::PartialSuccess)) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::testing::TestHost;
    use crate::model::testing::FakeTarget;
    use crate::model::{CleanOutcome, Detection};
    use crate::picker::Command;
    use crate::picker::testing::FakeScreen;
    use std::sync::Arc;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Lets a test keep a handle on a fake target the catalog owns.
    struct Shared(Arc<FakeTarget>);

    impl Target for Shared {
        fn meta(&self) -> &crate::model::TargetMeta {
            self.0.meta()
        }
        fn detect(&self) -> Result<Detection, String> {
            self.0.detect()
        }
        fn analyze(&self) -> Result<crate::model::Analysis, String> {
            self.0.analyze()
        }
        fn can_clean(&self) -> bool {
            self.0.can_clean()
        }
        fn clean(&self, context: &CleanContext) -> Result<CleanOutcome, String> {
            self.0.clean(context)
        }
    }

    fn catalog(fakes: &[Arc<FakeTarget>]) -> Vec<Box<dyn Target>> {
        fakes.iter().map(|f| Box::new(Shared(f.clone())) as Box<dyn Target>).collect()
    }

    #[test]
    fn help_and_version() {
        let mut host = TestHost::default();
        let targets = catalog(&[Arc::new(FakeTarget::new("uv", None)), Arc::new(FakeTarget::new("scoop-cache", None))]);
        assert_eq!(run(&args(&["--help"]), &targets, &mut host), 0);
        let help = host.text();
        assert!(help.starts_with(&format!("Resik {VERSION} - safe cleanup")));
        assert!(help.contains("  -h, --help                Show this help."));
        assert!(
            help.contains("      --non-interactive     Never prompt; needs --all or --only, and --force to clean.")
        );
        assert!(help.contains("  -o, --only <ids>          Select specific target IDs"));
        assert!(help.contains("  uv           Fake uv\n  scoop-cache  Fake scoop-cache"));

        let mut host = TestHost::default();
        assert_eq!(run(&args(&["-v"]), &targets, &mut host), 0);
        assert_eq!(host.out, vec![format!("resik {VERSION}")]);
    }

    #[test]
    fn examples_use_real_options() {
        let help = help_text(&[]);
        let documents = [
            ("help text", help.as_str()),
            ("README.md", include_str!("../../README.md")),
            ("docs/RELEASING.md", include_str!("../../docs/RELEASING.md")),
        ];
        for (name, text) in documents {
            let mut options = 0;
            for line in text.lines().map(str::trim).filter(|l| l.starts_with("resik ")) {
                for word in line.split_whitespace().filter(|w| w.starts_with('-')) {
                    let option = word.split('=').next().unwrap();
                    assert!(OPTION_SPECS.iter().any(|o| o.long == option || o.short == option), "{name}: {line}");
                    options += 1;
                }
            }
            assert!(options > 0, "{name} has no resik examples");
        }
    }

    #[test]
    fn usage_errors_exit_2() {
        let targets = catalog(&[Arc::new(FakeTarget::new("uv", None))]);
        for (list, message) in [
            (&["--bogus"][..], "resik: Unknown option '--bogus'. See: resik --help"),
            (&["--report-path", "x.json", "--all"], "resik: Unknown option '--report-path'. See: resik --help"),
            (&["--non-interactive"], "resik: --non-interactive requires --all or --only <id>[,<id>...]."),
            (&["--all", "--only", "uv"], "resik: --all and --only cannot be used together."),
            (&["--only", "nope"], "resik: Unknown target ID(s): nope. Available targets: uv"),
        ] {
            let mut host = TestHost::default();
            assert_eq!(run(&args(list), &targets, &mut host), 2, "{list:?}");
            assert_eq!(host.err, vec![message.to_string()]);
        }
    }

    fn picker_host(commands: &[Command], answers: &[&str]) -> TestHost {
        let mut host = TestHost::interactive(answers);
        host.picker_mode = PickerMode::Keys;
        host.screen = FakeScreen::with_commands(commands);
        host
    }

    fn two_targets() -> (Arc<FakeTarget>, Arc<FakeTarget>, Vec<Box<dyn Target>>) {
        let a = Arc::new(FakeTarget::new("a", Some(1)));
        let b = Arc::new(FakeTarget::new("b", Some(1)));
        let targets = catalog(&[a.clone(), b.clone()]);
        (a, b, targets)
    }

    #[test]
    fn opens_the_picker_without_a_selection() {
        let (_, _, targets) = two_targets();
        for list in [&[][..], &["--force"]] {
            let mut host = picker_host(&[Command::Cancel], &[]);
            assert_eq!(run(&args(list), &targets, &mut host), 0);
            assert!(host.err.is_empty());
            assert_eq!(host.out[0], "Analyzing targets...");
            assert!(host.screen.lines[0].starts_with("Select targets to clean"));
            // Both targets were analyzed and can be selected.
            assert_eq!(
                host.screen.lines.iter().filter(|l| l.starts_with("  [ ] ") || l.starts_with("> [ ] ")).count(),
                2
            );
            assert!(host.text().ends_with("Cancelled. Nothing was changed."));
        }
    }

    #[test]
    fn cleans_only_the_picked_targets_after_confirmation() {
        let (a, b, targets) = two_targets();
        let mut host = picker_host(&[Command::Down, Command::Toggle, Command::Confirm], &["y"]);
        assert_eq!(run(&args(&[]), &targets, &mut host), 0);
        assert_eq!(host.prompts, ["Clean these targets? [y/N, a = yes to all]"]);
        assert_eq!((a.calls(), b.calls()), (0, 1));

        let mut host = picker_host(&[Command::Toggle, Command::Confirm], &["n"]);
        assert_eq!(run(&args(&[]), &targets, &mut host), 0);
        assert_eq!((a.calls(), b.calls()), (0, 1));
    }

    #[test]
    fn force_skips_the_confirmation_but_not_the_picker() {
        let (a, b, targets) = two_targets();
        let mut host = picker_host(&[Command::Toggle, Command::Confirm], &[]);
        assert_eq!(run(&args(&["-f"]), &targets, &mut host), 0);
        assert!(host.prompts.is_empty());
        assert_eq!((a.calls(), b.calls()), (1, 0));
    }

    #[test]
    fn changes_nothing_when_nothing_is_picked() {
        let (a, b, targets) = two_targets();
        let mut host = picker_host(&[Command::Confirm], &["y"]);
        assert_eq!(run(&args(&[]), &targets, &mut host), 0);
        assert!(host.prompts.is_empty());
        assert!(host.text().ends_with("Nothing selected. Nothing was changed."));
        assert_eq!((a.calls(), b.calls()), (0, 0));
    }

    #[test]
    fn dry_run_reports_only_the_picked_targets_and_never_cleans() {
        let (a, b, targets) = two_targets();
        let mut host = picker_host(&[Command::Toggle, Command::Confirm], &["y"]);
        assert_eq!(run(&args(&["--dry-run"]), &targets, &mut host), 0);
        assert!(host.screen.lines[0].contains("dry run; nothing will be changed"));
        assert!(host.prompts.is_empty());
        assert_eq!((a.calls(), b.calls()), (0, 0));
        assert!(host.out.contains(&"Dry run: nothing will be modified.".to_string()));
        assert!(host.out.iter().any(|l| l.starts_with("  a  ")));
        assert!(!host.out.iter().any(|l| l.starts_with("  b  ")));
        assert!(host.text().ends_with("To clean, run: resik --only a"));
    }

    #[test]
    fn uses_the_numbered_list_when_the_terminal_has_no_key_input() {
        let (a, b, targets) = two_targets();
        let mut host = TestHost::interactive(&["2", "y"]);
        host.picker_mode = PickerMode::Numbered;
        assert_eq!(run(&args(&[]), &targets, &mut host), 0);
        assert!(host.screen.lines.is_empty());
        assert_eq!((a.calls(), b.calls()), (0, 1));
    }

    #[test]
    fn exits_2_without_analyzing_when_nobody_can_answer_the_picker() {
        let analyzed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = analyzed.clone();
        let target = Arc::new(FakeTarget::new("a", None).with_analyze(move || {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(Default::default())
        }));
        let mut host = TestHost::interactive(&[]);
        assert_eq!(run(&args(&[]), &catalog(&[target]), &mut host), 2);
        assert_eq!(
            host.err,
            ["resik: Interactive selection needs a terminal. Use --all or --only <id>[,<id>...]. See: resik --help"]
        );
        assert!(!analyzed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(host.out.is_empty());
    }

    #[test]
    fn empty_catalog() {
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--all", "--dry-run"]), &[], &mut host), 0);
        assert_eq!(host.out, vec!["No cleanup targets are registered yet."]);
    }

    #[test]
    fn dry_run_never_cleans() {
        let uv = Arc::new(FakeTarget::new("uv", Some(2048)));
        let missing = Arc::new(FakeTarget::new("npm", None).with_detect(|| Ok(Detection::missing("no npm."))));
        let targets = catalog(&[uv.clone(), missing]);
        let mut host = TestHost::interactive(&["y"]);
        assert_eq!(run(&args(&["--dry-run", "--all"]), &targets, &mut host), 0);
        assert_eq!(uv.calls(), 0);
        assert!(host.prompts.is_empty());
        let text = host.text();
        assert!(text.starts_with("Dry run: analyzing selected targets. Nothing will be modified."));
        assert!(text.ends_with("To clean, run: resik --only uv"));
        assert!(!text.contains("Not found"));

        let mut host = TestHost::default();
        run(&args(&["--dry-run", "--only", "uv,npm"]), &targets, &mut host);
        assert!(host.text().contains("Not found: npm"));
    }

    #[test]
    fn dry_run_with_failed_analysis_exits_1() {
        let bad = Arc::new(FakeTarget::new("bad", None).with_analyze(|| Err("x".to_string())));
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--dry-run", "--all"]), &catalog(&[bad]), &mut host), 1);
    }

    #[test]
    fn cleanup_requires_confirmation_without_a_terminal() {
        let uv = Arc::new(FakeTarget::new("uv", Some(1)));
        let targets = catalog(std::slice::from_ref(&uv));
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--all"]), &targets, &mut host), 2);
        assert_eq!(
            host.err,
            vec!["resik: Cleanup needs confirmation. Add --force to confirm without a prompt, or use --dry-run."]
        );
        let mut host = TestHost::interactive(&["y"]);
        assert_eq!(run(&args(&["--all", "--non-interactive"]), &targets, &mut host), 2);
        assert_eq!(uv.calls(), 0);
    }

    #[test]
    fn declining_cleans_nothing() {
        let uv = Arc::new(FakeTarget::new("uv", Some(1)));
        let targets = catalog(std::slice::from_ref(&uv));
        for answer in ["n", "", "maybe"] {
            let mut host = TestHost::interactive(&[answer]);
            assert_eq!(run(&args(&["--only", "uv"]), &targets, &mut host), 0);
            assert_eq!(host.prompts, vec!["Clean these targets? [y/N, a = yes to all]"]);
            assert!(host.text().ends_with("Cancelled. Nothing was changed."));
        }
        let mut host = TestHost::interactive(&[]);
        assert_eq!(run(&args(&["--only", "uv"]), &targets, &mut host), 0);
        assert_eq!(uv.calls(), 0);
    }

    #[test]
    fn confirmed_cleanup_and_accept_all() {
        let uv = Arc::new(FakeTarget::new("uv", Some(1)));
        let targets = catalog(std::slice::from_ref(&uv));
        let mut host = TestHost::interactive(&["y"]);
        assert_eq!(run(&args(&["--only", "uv"]), &targets, &mut host), 0);
        assert_eq!(uv.calls(), 1);
        let context = uv.last_context.lock().unwrap().unwrap();
        assert!(context.can_prompt && !context.accept_all);
        assert!(host.text().contains("Measured cache reduction:  10 B"));

        let mut host = TestHost::interactive(&["a"]);
        run(&args(&["--only", "uv"]), &targets, &mut host);
        assert!(uv.last_context.lock().unwrap().unwrap().accept_all);
    }

    #[test]
    fn force_skips_only_the_first_prompt_and_never_accepts_all() {
        let uv = Arc::new(FakeTarget::new("uv", Some(1)));
        let targets = catalog(std::slice::from_ref(&uv));
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--only", "uv", "--force", "--non-interactive"]), &targets, &mut host), 0);
        assert!(host.prompts.is_empty());
        let context = uv.last_context.lock().unwrap().unwrap();
        assert!(!context.can_prompt && !context.accept_all);

        let mut host = TestHost::interactive(&[]);
        run(&args(&["--only", "uv", "--force"]), &targets, &mut host);
        let context = uv.last_context.lock().unwrap().unwrap();
        assert!(context.can_prompt && !context.accept_all);
    }

    #[test]
    fn only_ready_targets_are_cleaned_and_failures_exit_1() {
        let report_only = Arc::new(FakeTarget::new("gradle", Some(5)).analysis_only());
        let skipped = Arc::new(FakeTarget::new("npm", None).with_detect(|| Ok(Detection::missing("no npm."))));
        let failing = Arc::new(FakeTarget::new("pip", Some(1)).with_clean(|_| Err("boom".to_string())));
        let fine = Arc::new(FakeTarget::new("uv", Some(1)));
        let targets = catalog(&[report_only.clone(), skipped.clone(), failing.clone(), fine.clone()]);
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--all", "--force"]), &targets, &mut host), 1);
        assert_eq!((report_only.calls(), skipped.calls(), failing.calls(), fine.calls()), (0, 0, 1, 1));
        assert!(host.text().contains("Resik will clean 2 targets"));
        assert!(host.text().contains("Cleanup failed: boom"));
    }

    #[test]
    fn explicit_only_targets_need_only() {
        let bin = Arc::new(FakeTarget::new("recycle-bin", Some(1)).with_meta(|m| m.explicit_only()));
        let targets = catalog(std::slice::from_ref(&bin));
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--all", "--force"]), &targets, &mut host), 0);
        assert_eq!(bin.calls(), 0);
        assert_eq!(host.out, vec!["No cleanup targets are registered yet."]);
        let mut host = TestHost::default();
        assert_eq!(run(&args(&["--only", "recycle-bin", "--force"]), &targets, &mut host), 0);
        assert_eq!(bin.calls(), 1);
    }

    #[test]
    fn nothing_to_clean() {
        let report_only = Arc::new(FakeTarget::new("gradle", Some(5)).analysis_only());
        let mut host = TestHost::interactive(&["y"]);
        assert_eq!(run(&args(&["--all"]), &catalog(&[report_only]), &mut host), 0);
        assert!(host.prompts.is_empty());
        assert!(host.text().ends_with("Nothing to clean."));
    }
}
