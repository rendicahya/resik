//! PyTorch Inductor and Triton compilation caches (torch-inductor, triton),
//! from DeveloperCleanup/PyTorch.ps1. Neither tool has a command to clear its
//! cache, so Resik deletes the cache folder's contents itself with
//! `measured_deletion` (links are not followed); the folder is kept. Both
//! caches are rebuilt on the next run, which compiles more slowly once.
//!
//!   torch-inductor  TORCHINDUCTOR_CACHE_DIR, else <temp>\torchinductor_<user>
//!                   (torch/_inductor/runtime/cache_dir_utils.py). <temp> is
//!                   Python's tempfile.gettempdir(): TMPDIR, TEMP, or TMP.
//!                   <user> is getpass.getuser() (LOGNAME, USER, LNAME, or
//!                   USERNAME) with \ / : * ? " < > | replaced by _. It also
//!                   holds the Triton kernels Inductor compiles
//!                   (triton\<device>).
//!   triton          TRITON_CACHE_DIR, else <TRITON_HOME or ~>\.triton\cache
//!                   (triton/knobs.py). .triton\dump and .triton\override,
//!                   which hold debug output and kernels replaced by hand, are
//!                   not touched.
//!
//! The default folders are created by these tools alone. A folder set with
//! TORCHINDUCTOR_CACHE_DIR or TRITON_CACHE_DIR could be shared with other
//! data, so Resik only reports its size: such a target has no `clean` (like
//! windows-update without administrator rights), and `clean` checks again.
//! Verified against the PyTorch and Triton sources on GitHub; neither was
//! installed when this was written.

use std::path::Path;

use super::Env;
use crate::cleanup;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

/// A cache folder, and the environment variable that set it (empty for the
/// default location).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheLocation {
    pub path: String,
    pub variable: &'static str,
}

fn first(env: &Env, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| env.var(name))
}

pub fn torch_inductor_location(env: &Env) -> CacheLocation {
    if let Some(configured) = env.var("TORCHINDUCTOR_CACHE_DIR") {
        return CacheLocation {
            path: filesystem::expand_configured_path(&configured),
            variable: "TORCHINDUCTOR_CACHE_DIR",
        };
    }
    let (Some(temp), Some(user)) =
        (first(env, &["TMPDIR", "TEMP", "TMP"]), first(env, &["LOGNAME", "USER", "LNAME", "USERNAME"]))
    else {
        return CacheLocation { path: String::new(), variable: "" };
    };
    let user: String = user.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    CacheLocation {
        path: super::join(&filesystem::expand_configured_path(&temp), &format!("torchinductor_{user}")),
        variable: "",
    }
}

pub fn triton_location(env: &Env) -> CacheLocation {
    if let Some(configured) = env.var("TRITON_CACHE_DIR") {
        return CacheLocation { path: filesystem::expand_configured_path(&configured), variable: "TRITON_CACHE_DIR" };
    }
    let home =
        env.var("TRITON_HOME").map(|h| filesystem::expand_configured_path(&h)).or_else(|| env.var("USERPROFILE"));
    match home {
        Some(home) => CacheLocation { path: super::join(&home, r".triton\cache"), variable: "" },
        None => CacheLocation { path: String::new(), variable: "" },
    }
}

pub struct CompileCache {
    meta: TargetMeta,
    name: &'static str,
    locate: fn(&Env) -> CacheLocation,
    pub(super) env: Env,
}

impl CompileCache {
    fn location(&self) -> CacheLocation {
        (self.locate)(&self.env)
    }
}

pub fn torch_inductor() -> CompileCache {
    CompileCache {
        meta: TargetMeta::new(
            "torch-inductor",
            "PyTorch Inductor cache",
            Category::Developer,
            Risk::Low,
            "Deletes the kernels that torch.compile (TorchInductor) compiled, in %TEMP%\\torchinductor_<user>. PyTorch \
             compiles them again, so the next run of a compiled model starts more slowly. Not cleaned when \
             TORCHINDUCTOR_CACHE_DIR moves the cache.",
        ),
        name: "PyTorch Inductor cache",
        locate: torch_inductor_location,
        env: Env::default(),
    }
}

pub fn triton() -> CompileCache {
    CompileCache {
        meta: TargetMeta::new(
            "triton",
            "Triton kernel cache",
            Category::Developer,
            Risk::Low,
            "Deletes the GPU kernels Triton compiled, in ~\\.triton\\cache (or TRITON_HOME). Triton compiles them again \
             on the next run. Kernels you replaced by hand (.triton\\override) are kept. Not cleaned when \
             TRITON_CACHE_DIR moves the cache.",
        ),
        name: "Triton kernel cache",
        locate: triton_location,
        env: Env::default(),
    }
}

impl Target for CompileCache {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let location = self.location();
        if location.path.is_empty() || !Path::new(&location.path).is_dir() {
            return Ok(Detection::missing(&format!("No {} at {}.", self.name, location.path)));
        }
        Ok(Detection { available: true, details: location.path })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let location = self.location();
        if let Some(issue) = filesystem::safety_issue(&location.path) {
            return Err(format!("Refusing to clean the {}: {issue}", self.name));
        }
        let size = filesystem::measure_directory_content(Path::new(&location.path), "*");
        let mut details = format!("{} ({} files)", location.path, size.files);
        if size.unreadable > 0 {
            details.push_str(&format!("; {} folder(s) could not be read", size.unreadable));
        }
        if !location.variable.is_empty() {
            details.push_str(&format!(
                ". {} sets this folder, so Resik does not clean it; delete its contents yourself if it holds only \
                 this cache",
                location.variable
            ));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    /// Analysis-only while an environment variable moves the cache.
    fn can_clean(&self) -> bool {
        self.location().variable.is_empty()
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        let location = self.location();
        if !location.variable.is_empty() {
            return Ok(CleanOutcome::skipped(&format!(
                "{} sets the {} folder; Resik cleans only the default location. Nothing was changed.",
                location.variable, self.name
            )));
        }
        if location.path.is_empty() || !Path::new(&location.path).is_dir() {
            return Ok(CleanOutcome::skipped(&format!("No {} at {}; nothing to clean.", self.name, location.path)));
        }
        cleanup::measured_deletion(
            &location.path,
            "*",
            "Close Python programs that use PyTorch or Triton, then try again.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    const TEMP: &str = r"C:\Users\me\AppData\Local\Temp";

    #[test]
    fn puts_the_inductor_cache_in_the_temp_folder_named_after_the_user() {
        let location = torch_inductor_location(&Env::fake(&[("TEMP", TEMP), ("USERNAME", "me")]));
        assert_eq!(location, CacheLocation { path: format!(r"{TEMP}\torchinductor_me"), variable: "" });
    }

    #[test]
    fn checks_tmpdir_before_temp_and_logname_before_username_as_python_does() {
        let env = Env::fake(&[("TEMP", TEMP), ("TMPDIR", r"D:\tmp"), ("USERNAME", "me"), ("LOGNAME", "other")]);
        assert_eq!(torch_inductor_location(&env).path, r"D:\tmp\torchinductor_other");
    }

    #[test]
    fn replaces_characters_windows_does_not_allow_in_the_user_name() {
        let env = Env::fake(&[("TEMP", TEMP), ("USERNAME", r"DOMAIN\me")]);
        assert_eq!(torch_inductor_location(&env).path, format!(r"{TEMP}\torchinductor_DOMAIN_me"));
    }

    #[test]
    fn notes_when_torchinductor_cache_dir_sets_the_folder() {
        let env = Env::fake(&[("TEMP", TEMP), ("TORCHINDUCTOR_CACHE_DIR", r"D:\caches\inductor")]);
        assert_eq!(
            torch_inductor_location(&env),
            CacheLocation { path: r"D:\caches\inductor".to_string(), variable: "TORCHINDUCTOR_CACHE_DIR" }
        );
    }

    #[test]
    fn puts_the_triton_cache_in_the_profile_or_under_triton_home() {
        let profile = crate::win::user_profile();
        assert_eq!(triton_location(&Env::fake(&[("USERPROFILE", &profile)])).path, format!(r"{profile}\.triton\cache"));
        let location = triton_location(&Env::fake(&[("USERPROFILE", &profile), ("TRITON_HOME", r"D:\triton-home")]));
        assert_eq!(location, CacheLocation { path: r"D:\triton-home\.triton\cache".to_string(), variable: "" });
        let moved = triton_location(&Env::fake(&[("TRITON_CACHE_DIR", r"D:\caches\triton")]));
        assert_eq!(moved.variable, "TRITON_CACHE_DIR");
    }

    /// The Inductor cache in <temp>\Temp\torchinductor_me and the Triton
    /// cache under <temp>\home.
    fn setup() -> (TempDir, CompileCache, CompileCache) {
        let base = TempDir::new();
        base.file(r"Temp\torchinductor_me\fxgraph\ab\entry", 1000);
        base.file(r"Temp\torchinductor_me\triton\0\KEY\kernel.cubin", 500);
        base.file(r"home\.triton\cache\KEYA\kernel.json", 300);
        base.file(r"home\.triton\override\KEYB\kernel.ptx", 70);
        let temp = base.path().join("Temp").to_string_lossy().into_owned();
        let home = base.path().join("home").to_string_lossy().into_owned();
        let inductor = CompileCache { env: Env::fake(&[("TEMP", &temp), ("USERNAME", "me")]), ..torch_inductor() };
        let triton = CompileCache { env: Env::fake(&[("USERPROFILE", &home)]), ..triton() };
        (base, inductor, triton)
    }

    #[test]
    fn is_not_detected_without_the_cache_folder() {
        let (base, inductor, _triton) = setup();
        std::fs::remove_dir_all(base.path().join(r"Temp\torchinductor_me")).unwrap();
        assert!(analyze_target(&inductor).message.starts_with("Not detected: "));
    }

    #[test]
    fn measures_each_cache_without_changing_it() {
        let (base, inductor, triton) = setup();
        assert_eq!(analyze_target(&inductor).estimated_bytes, Some(1500));
        assert_eq!(analyze_target(&triton).estimated_bytes, Some(300));
        assert!(base.path().join(r"Temp\torchinductor_me\fxgraph\ab\entry").exists());
    }

    #[test]
    fn empties_the_inductor_cache_and_keeps_the_folder() {
        let (base, inductor, _triton) = setup();
        let result = clean_target(&inductor, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(1500));
        let folder = base.path().join(r"Temp\torchinductor_me");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn empties_the_triton_cache_but_keeps_kernels_replaced_by_hand() {
        let (base, _inductor, triton) = setup();
        let result = clean_target(&triton, None, CleanContext::default());
        assert_eq!(result.status, Status::Success, "{}", result.message);
        assert_eq!(result.measured_bytes, Some(300));
        assert!(!base.path().join(r"home\.triton\cache\KEYA").exists());
        assert!(base.path().join(r"home\.triton\override\KEYB\kernel.ptx").exists());
    }

    #[test]
    fn reports_partial_success_when_a_kernel_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, inductor, _triton) = setup();
        let kernel = base.path().join(r"Temp\torchinductor_me\triton\0\KEY\kernel.cubin");
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&kernel).unwrap();
        let result = clean_target(&inductor, None, CleanContext::default());
        drop(held);
        assert_eq!(result.status, Status::PartialSuccess);
        assert_eq!(result.measured_bytes, Some(1000));
        assert!(result.message.contains("Close Python programs"), "{}", result.message);
    }

    #[test]
    fn only_reports_a_cache_that_an_environment_variable_moved() {
        let base = TempDir::new();
        base.file(r"inductor\fxgraph\entry", 1500);
        let target = CompileCache {
            env: Env::fake(&[("TORCHINDUCTOR_CACHE_DIR", &base.path().join("inductor").to_string_lossy())]),
            ..torch_inductor()
        };
        assert!(!target.can_clean());
        let result = analyze_target(&target);
        assert_eq!(result.estimated_bytes, Some(1500));
        assert!(result.message.contains("TORCHINDUCTOR_CACHE_DIR sets this folder, so Resik does not clean it"));
        assert_eq!(target.clean(&CleanContext::default()).unwrap().status, Status::Skipped);
        assert!(base.path().join(r"inductor\fxgraph\entry").exists());
    }

    #[test]
    fn refuses_a_protected_location() {
        let target = CompileCache {
            env: Env::fake(&[("TORCHINDUCTOR_CACHE_DIR", &filesystem::local_app_data())]),
            ..torch_inductor()
        };
        assert!(analyze_target(&target).message.contains("protected location"));
        let default = CompileCache {
            locate: |_| CacheLocation { path: filesystem::local_app_data(), variable: "" },
            ..torch_inductor()
        };
        assert!(analyze_target(&default).message.contains("protected location"));
        assert_eq!(clean_target(&default, None, CleanContext::default()).status, Status::Failed);
    }
}
