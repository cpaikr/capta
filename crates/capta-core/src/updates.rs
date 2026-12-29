//! Release checks use wall time so a restart or a sleeping PC counts towards the day.
use semver::{BuildMetadata, Version};
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
pub struct Checks {
    attempted: Option<u64>,
    available: Option<Version>,
    notified: Option<Version>,
    /// None when idle. A running check remembers whether a user asked for its result.
    #[serde(skip)]
    manual: Option<bool>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Silent,
    Failed,
    Current,
    Available(String),
}

fn installed() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo version")
}

fn newer(version: &Version) -> bool {
    version.pre.is_empty() && version.cmp_precedence(&installed()).is_gt()
}

impl Checks {
    pub fn restore(data: &[u8]) -> Self {
        let mut checks: Self = serde_json::from_slice(data).unwrap_or_default();
        checks.available = checks.available.filter(newer);
        checks
    }

    pub fn snapshot(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("plain release versions and timestamp")
    }

    pub fn available(&self) -> Option<String> {
        self.available.as_ref().map(ToString::to_string)
    }

    /// A manual request can join an automatic check already in flight.
    pub fn begin(&mut self, now: u64, manual: bool, enabled: bool) -> bool {
        if let Some(requested) = &mut self.manual {
            *requested |= manual;
            return false;
        }
        let recent = self.attempted.is_some_and(|last| now >= last && now - last < 86_400);
        if !manual && (!enabled || recent) {
            return false;
        }
        self.attempted = Some(now);
        self.manual = Some(manual);
        true
    }

    pub fn finish(&mut self, body: &[u8], enabled: bool) -> Notice {
        let Some(manual) = self.manual.take() else { return Notice::Silent };
        if !manual && !enabled {
            return Notice::Silent;
        }
        let failed = if manual { Notice::Failed } else { Notice::Silent };
        let Ok(release) = serde_json::from_slice::<Release>(body) else { return failed };
        if release.draft || release.prerelease {
            return failed;
        }
        let tag = &release.tag_name;
        let Ok(mut version) = Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else { return failed };
        if !version.pre.is_empty() {
            return failed;
        }
        version.build = BuildMetadata::EMPTY;
        self.available = Some(version.clone()).filter(newer);
        if self.available.is_none() {
            return if manual { Notice::Current } else { Notice::Silent };
        }
        if !manual && self.notified.as_ref() == Some(&version) {
            return Notice::Silent;
        }
        self.notified = Some(version.clone());
        Notice::Available(version.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false,"html_url":"ignored"}))
            .unwrap()
    }

    #[test]
    fn ignores_build_metadata_and_drops_an_installed_offer() {
        let current = installed();
        let mut checks = Checks { available: Some(current.clone()), ..Checks::default() };
        checks = Checks::restore(&checks.snapshot());
        assert_eq!(checks.available(), None);
        assert!(checks.begin(100, true, true));
        assert_eq!(checks.finish(&release(&format!("v{current}+test")), true), Notice::Current);
    }

    #[test]
    fn disabling_during_a_check_suppresses_the_result() {
        let mut checks = Checks::default();
        assert!(checks.begin(0, false, true));
        assert_eq!(checks.finish(&release("v99.0.0"), false), Notice::Silent);
        assert_eq!(checks.available(), None);
    }

    #[test]
    fn daily_even_after_failure_or_restart_and_manual_can_join() {
        let mut checks = Checks::default();
        assert!(!checks.begin(100, false, false));
        assert!(checks.begin(100, false, true));
        let mut restarted = Checks::restore(&checks.snapshot());
        assert!(!restarted.begin(86_499, false, true));
        assert!(restarted.begin(86_500, false, true));
        assert_eq!(restarted.finish(&[], true), Notice::Silent);
        assert!(!restarted.begin(86_501, false, true));
        assert!(restarted.begin(50, false, true)); // clock moved back
        assert!(!restarted.begin(51, true, false));
        assert_eq!(restarted.finish(&[], false), Notice::Failed);
        assert!(restarted.begin(52, true, false));
        assert_eq!(restarted.finish(&release(env!("CARGO_PKG_VERSION")), false), Notice::Current);
    }

    #[test]
    fn stable_versions_only_and_no_repeat_on_restart() {
        let mut checks = Checks::restore(b"broken");
        let next = format!("{}.10.0", installed().major + 1);
        let body = release(&format!("v{next}+build"));
        assert!(checks.begin(0, false, true));
        assert_eq!(checks.finish(&body, true), Notice::Available(next.clone()));
        let mut checks = Checks::restore(&checks.snapshot());
        assert_eq!(checks.available(), Some(next.clone()));
        assert!(checks.begin(86_400, false, true));
        assert_eq!(checks.finish(&release(&next), true), Notice::Silent);
        assert!(checks.begin(86_401, true, false));
        assert_eq!(checks.finish(&body, false), Notice::Available(next.clone()));
        for invalid in [
            release("v1"),
            release("99.0.0-rc.1"),
            b"{}".to_vec(),
            br#"{"tag_name":"v99.0.0","draft":true,"prerelease":false}"#.to_vec(),
            br#"{"tag_name":"v99.0.0","draft":false,"prerelease":true}"#.to_vec(),
        ] {
            assert!(checks.begin(90_000, true, true));
            assert_eq!(checks.finish(&invalid, true), Notice::Failed);
            assert_eq!(checks.available(), Some(next.clone()));
        }
        assert!(checks.begin(90_000, true, true));
        assert_eq!(checks.finish(&release("0.0.0"), true), Notice::Current);
        assert_eq!(checks.available(), None);
    }
}
