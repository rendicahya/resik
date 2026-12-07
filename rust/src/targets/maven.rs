//! Maven local repository target (maven, analysis only), from
//! DeveloperCleanup/Maven.ps1 (https://maven.apache.org/settings.html).
//!
//! Maven has no command that cleans the whole local repository
//! (dependency:purge-local-repository works on one project at a time), and the
//! repository holds artifacts that offline builds and locally installed
//! projects depend on. Resik therefore only reports its size, and never
//! deletes it.
//!
//! The repository is <localRepository> in %USERPROFILE%\.m2\settings.xml, else
//! %USERPROFILE%\.m2\repository. ${user.home} and ${env.NAME} in the setting
//! are expanded; other expressions are reported as unsupported. A
//! localRepository set only in the Maven installation's conf\settings.xml or
//! with -Dmaven.repo.local is not detected.

use std::path::Path;

use super::Env;
use crate::filesystem;
use crate::model::{Analysis, Category, CleanContext, CleanOutcome, Detection, Risk, Target, TargetMeta};

pub struct Maven {
    meta: TargetMeta,
    pub(super) env: Env,
}

impl Default for Maven {
    fn default() -> Self {
        Maven {
            meta: TargetMeta::new(
                "maven",
                "Maven local repository",
                Category::Developer,
                Risk::Medium,
                "Analysis only: reports the size of the Maven local repository. It holds the dependencies of your \
                 projects and artifacts you installed locally, and Maven has no command to clean it, so Resik does \
                 not delete anything here.",
            ),
            env: Env::default(),
        }
    }
}

/// Replaces each ${env.NAME} (NAME made of letters, digits, and _) with the
/// variable's value, or nothing when it is not set.
fn expand_env_references(text: &str, env: &Env) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${env.") {
        let after = &rest[start + "${env.".len()..];
        let length = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
        if length == 0 || !after[length..].starts_with('}') {
            result.push_str(&rest[..start + 1]);
            rest = &rest[start + 1..];
            continue;
        }
        result.push_str(&rest[..start]);
        result.push_str(&env.var(&after[..length]).unwrap_or_default());
        rest = &after[length + 1..];
    }
    result.push_str(rest);
    result
}

impl Maven {
    fn user_home(&self) -> String {
        self.env.var("USERPROFILE").unwrap_or_else(crate::win::user_profile)
    }

    fn repository(&self) -> Result<String, String> {
        let user_home = self.user_home();
        let mut path = super::join(&user_home, r".m2\repository");
        let settings_file = super::join(&user_home, r".m2\settings.xml");
        if Path::new(&settings_file).is_file() {
            let settings =
                crate::xml::load(&settings_file).map_err(|e| format!("Could not read {settings_file}: {e}"))?;
            let node = (settings.local_name() == "settings")
                .then(|| settings.children.iter().find(|c| c.local_name() == "localRepository"))
                .flatten();
            if let Some(node) = node.filter(|n| !n.text.trim().is_empty()) {
                let configured = node.text.trim().replace("${user.home}", &user_home);
                let configured = expand_env_references(&configured, &self.env);
                if configured.contains("${") {
                    return Err(format!(
                        "The localRepository setting in {settings_file} uses an expression Resik does not expand: \
                         {configured}"
                    ));
                }
                path = configured.replace('/', "\\");
            }
        }
        let path = path.trim_end_matches('\\').to_string();
        if let Some(issue) = filesystem::safety_issue(&path) {
            return Err(format!("Not measuring the Maven repository: {issue}"));
        }
        Ok(crate::util::full_path(&path).unwrap_or(path))
    }
}

impl Target for Maven {
    fn meta(&self) -> &TargetMeta {
        &self.meta
    }

    fn detect(&self) -> Result<Detection, String> {
        let repository = self.repository()?;
        if !Path::new(&repository).is_dir() {
            return Ok(Detection::missing(&format!("No Maven local repository at {repository}")));
        }
        Ok(Detection { available: true, details: repository })
    }

    fn analyze(&self) -> Result<Analysis, String> {
        let repository = self.repository()?;
        let size = filesystem::measure_directory(Path::new(&repository));
        let mut details =
            format!("{repository} ({} files). Maven has no command to clean it; Resik does not clean it.", size.files);
        if size.unreadable > 0 {
            details.push_str(&format!(" {} folder(s) could not be read.", size.unreadable));
        }
        Ok(Analysis { estimated_bytes: Some(size.bytes), details })
    }

    fn can_clean(&self) -> bool {
        false
    }

    fn clean(&self, _context: &CleanContext) -> Result<CleanOutcome, String> {
        Err("maven is analysis only.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze_target;
    use crate::cleanup::clean_target;
    use crate::model::Status;
    use crate::test_support::TempDir;

    fn setup() -> (TempDir, Maven) {
        let home = TempDir::new();
        home.file(r".m2\repository\org\x\1.0\x-1.0.jar", 1500);
        let target = Maven { env: Env::fake(&[("USERPROFILE", &home.str())]), ..Maven::default() };
        (home, target)
    }

    /// settings.xml as PowerShell 5.1's Set-Content -Encoding UTF8 writes it:
    /// with a byte order mark.
    fn write_settings(home: &TempDir, settings: &str) {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(settings.as_bytes());
        std::fs::write(home.path().join(r".m2\settings.xml"), bytes).unwrap();
    }

    #[test]
    fn defaults_to_m2_repository() {
        let (home, target) = setup();
        assert_eq!(target.repository().unwrap(), format!(r"{}\.m2\repository", home.str()));
    }

    #[test]
    fn reads_local_repository_from_settings_xml() {
        for (value, expected) in [
            ("${user.home}/custom/repo", r"{home}\custom\repo"),
            (r"${env.RESIK_TEST_M2}\repo", r"{home}\from-env\repo"),
            (r"C:\maven-repo", r"C:\maven-repo"),
        ] {
            let (home, _) = setup();
            let from_env = home.path().join("from-env").to_string_lossy().into_owned();
            let target = Maven {
                env: Env::fake(&[("USERPROFILE", &home.str()), ("RESIK_TEST_M2", &from_env)]),
                ..Maven::default()
            };
            write_settings(
                &home,
                &format!(
                    "<settings xmlns=\"http://maven.apache.org/SETTINGS/1.2.0\"><localRepository>{value}</localRepository></settings>\r\n"
                ),
            );
            assert_eq!(target.repository().unwrap(), expected.replace("{home}", &home.str()), "{value}");
        }
    }

    #[test]
    fn rejects_an_expression_it_cannot_expand() {
        let (home, target) = setup();
        write_settings(&home, "<settings><localRepository>${repo.root}/m2</localRepository></settings>");
        let error = target.repository().unwrap_err();
        assert!(error.contains("does not expand"), "{error}");
    }

    #[test]
    fn reports_an_unreadable_settings_file() {
        let (home, target) = setup();
        write_settings(&home, "<settings><localRepository>");
        assert!(target.repository().unwrap_err().starts_with("Could not read "));
    }

    #[test]
    fn measures_the_repository() {
        let (_home, target) = setup();
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(1500));
        assert!(
            result.message.ends_with("(1 files). Maven has no command to clean it; Resik does not clean it."),
            "{}",
            result.message
        );
        assert_eq!(clean_target(&target, None, CleanContext::default()).status, Status::Unsupported);
    }

    #[test]
    fn expands_only_well_formed_env_references() {
        let env = Env::fake(&[("A_1", "x")]);
        assert_eq!(
            expand_env_references("${env.A_1}/${env.MISSING}/${env.}/${env.b-c}", &env),
            "x//${env.}/${env.b-c}"
        );
    }
}
