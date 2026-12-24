use super::*;

const SESSION: &str = "52b41c61-e23c-4b7c-8b60-809c347451b5";

struct Fixture {
    _temp: tempfile::TempDir,
    home: HomeLayout,
    group: String,
    cwd: std::path::PathBuf,
    config: std::path::PathBuf,
    command: Vec<String>,
    env: BTreeMap<String, String>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("fixture");
        let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
        let group = cccc_core::GroupStore::new(home.clone())
            .expect("store")
            .create("Claude resume failure", "")
            .expect("group")
            .group_id;
        let cwd = temp.path().join("workspace");
        std::fs::create_dir(&cwd).expect("workspace");
        let fixture = Self {
            config: temp.path().join("claude"),
            _temp: temp,
            home,
            group,
            cwd,
            command: vec!["claude".into()],
            env: BTreeMap::new(),
        };
        fixture.success();
        fixture
    }

    fn launch(&self) -> ClaudeLaunch<'_> {
        ClaudeLaunch {
            cwd: &self.cwd,
            command: &self.command,
            environment: &self.env,
            config_dir: &self.config,
        }
    }

    fn prepare(&self) -> io::Result<Option<ResumeAttempt>> {
        prepare_managed(&self.home, &self.group, "worker", &self.launch())
    }

    fn success(&self) {
        record_managed(
            &self.home,
            &self.group,
            "worker",
            &self.launch(),
            SESSION,
            true,
        )
        .expect("record success");
    }

    fn failure(&self, attempt: &ResumeAttempt, blocked: bool) -> Option<String> {
        record_resume_failure(
            &self.home,
            &self.group,
            "worker",
            attempt,
            "Safe fixture diagnosis",
            blocked,
        )
        .expect("record failure")
    }

    fn receipt(&self) -> Map<String, Value> {
        super::super::read(&self.home, &self.group, "worker").expect("receipt")
    }
}

#[test]
fn only_a_known_path_change_selects_cold_resume_and_preserves_the_other_fences() {
    let mut f = Fixture::new();
    f.env.insert("PATH".into(), "/before/bin:/usr/bin".into());
    f.success();
    assert!(!f.prepare().expect("same launch").expect("resume").cold_only);
    f.env
        .insert("CLAUDE_CONFIG_DIR".into(), "/other/value".into());
    assert_eq!(
        decision::refused(&f.prepare().err().expect("changed store")),
        Some(Conflict::Storage)
    );
    f.env.remove("CLAUDE_CONFIG_DIR");
    f.env.insert("PATH".into(), "/after/bin:/usr/bin".into());
    let attempt = f.prepare().expect("PATH changed").expect("cold resume");
    assert_eq!(attempt.session_id, SESSION);
    assert!(attempt.cold_only);

    // A PATH allowance is not permission to bypass a previously paused resume.
    f.failure(&attempt, true);
    assert!(is_resume_blocked(
        &f.prepare().err().expect("paused resume")
    ));
}

#[test]
fn a_changed_launch_never_turns_a_blocked_conversation_into_a_new_one() {
    let mut f = Fixture::new();
    let attempt = f.prepare().expect("prepare").expect("session");
    f.failure(&attempt, true);
    let blocked = f.receipt();
    // A model the resume can apply still needs the explicit retry first.
    f.command.extend(["--model".into(), "sonnet".into()]);
    assert!(is_resume_blocked(&f.prepare().err().expect("still paused")));
    // A change it cannot apply says so, before the pause.
    f.env.insert("PROVIDER_SETTING".into(), "other".into());
    assert_eq!(
        decision::refused(&f.prepare().err().expect("refused")),
        Some(Conflict::Settings)
    );
    assert_eq!(
        f.receipt(),
        blocked,
        "preparation must not erase or advance the old binding"
    );
}
