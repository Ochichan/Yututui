use super::*;

#[test]
fn capability_policy_truth_table_is_explicit_and_write_implies_persistence() {
    let cases = [
        (CliPersistenceCapability::NotRequired, false, false),
        (CliPersistenceCapability::ReadOnly, true, false),
        (CliPersistenceCapability::Writer, true, true),
    ];
    for (capability, requires_persistence, allows_writes) in cases {
        assert_eq!(
            capability.requires_persistence(),
            requires_persistence,
            "{capability:?} persistence policy"
        );
        assert_eq!(
            capability.allows_writes(),
            allows_writes,
            "{capability:?} write policy"
        );
        assert!(!capability.allows_writes() || capability.requires_persistence());
    }
}

#[derive(Clone, Copy)]
struct DeterministicFuzz(u64);

impl DeterministicFuzz {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn token(&mut self) -> String {
        const TOKENS: &[&str] = &[
            "",
            "auth",
            "spotify",
            "lastfm",
            "listenbrainz",
            "list",
            "jobs",
            "sessions",
            "session",
            "report",
            "review",
            "download",
            "organize",
            "import",
            "export",
            "backup",
            "resume",
            "status",
            "use",
            "unpin",
            "update",
            "reset",
            "diagnose",
            "privacy",
            "--cleanup",
            "--client-id",
            "--status",
            "--logout",
            "--help",
            "-h",
            "help",
            "--all",
            "--review",
            "--accepted",
            "--rejected",
            "--skipped",
            "--undecided",
            "--root",
            "--template",
            "--dry-run",
            "--apply",
            "--yes",
            "--unknown",
            "sp2yt-1",
            "/tmp/library",
        ];
        if !self.next().is_multiple_of(4) {
            return TOKENS[self.next() as usize % TOKENS.len()].to_owned();
        }

        const CHARS: &[char] = &[
            'a', 'Z', '0', '-', '_', '/', '\\', ' ', '\0', 'é', '한', '🦀', '\u{fffd}',
        ];
        let len = self.next() as usize % 24;
        (0..len)
            .map(|_| CHARS[self.next() as usize % CHARS.len()])
            .collect()
    }

    fn argv(&mut self) -> Vec<String> {
        let len = self.next() as usize % 12;
        (0..len).map(|_| self.token()).collect()
    }
}

fn model(command: OneShotCommand, args: &[String]) -> CliPersistenceCapability {
    match command {
        OneShotCommand::Auth => match args.first().map(String::as_str) {
            Some("lastfm" | "listenbrainz") => CliPersistenceCapability::Writer,
            Some("spotify") => model_spotify(&args[1..]),
            _ => CliPersistenceCapability::NotRequired,
        },
        OneShotCommand::Transfer => model_transfer(args),
        OneShotCommand::Doctor => {
            if args == ["privacy", "--cleanup"] {
                CliPersistenceCapability::Writer
            } else if matches!(
                args.first().map(String::as_str),
                Some("--help" | "-h" | "help")
            ) {
                CliPersistenceCapability::NotRequired
            } else {
                CliPersistenceCapability::ReadOnly
            }
        }
        OneShotCommand::Tools => match args.first().map(String::as_str) {
            None | Some("status") => CliPersistenceCapability::ReadOnly,
            Some("use" | "reset") if args.len() == 1 => CliPersistenceCapability::NotRequired,
            Some("use" | "unpin" | "update" | "reset" | "diagnose") => {
                CliPersistenceCapability::Writer
            }
            Some(_) => CliPersistenceCapability::NotRequired,
        },
        OneShotCommand::Update => CliPersistenceCapability::ReadOnly,
    }
}

fn model_spotify(args: &[String]) -> CliPersistenceCapability {
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--client-id" if index + 1 < args.len() => index += 2,
            "--status" | "--logout" => index += 1,
            "--client-id" | "--help" | "-h" => {
                return CliPersistenceCapability::NotRequired;
            }
            _ => return CliPersistenceCapability::NotRequired,
        }
    }
    CliPersistenceCapability::Writer
}

fn model_transfer(args: &[String]) -> CliPersistenceCapability {
    match args.first().map(String::as_str) {
        Some("list" | "jobs" | "sessions" | "session" | "report" | "download") => {
            CliPersistenceCapability::ReadOnly
        }
        Some("review") if args.len() == 1 => CliPersistenceCapability::NotRequired,
        Some("review") => match args.get(2).map(String::as_str) {
            None
            | Some(
                "--all" | "--review" | "--accepted" | "--rejected" | "--skipped" | "--undecided",
            ) => CliPersistenceCapability::ReadOnly,
            Some(_) => CliPersistenceCapability::Writer,
        },
        Some("organize") => model_organize(&args[1..]),
        Some("import" | "export" | "backup" | "resume") => CliPersistenceCapability::Writer,
        _ => CliPersistenceCapability::NotRequired,
    }
}

fn model_organize(args: &[String]) -> CliPersistenceCapability {
    let mut dry_run = false;
    let mut apply = false;
    let mut session_count = 0;
    let mut root_count = 0;
    let mut invalid = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--dry-run" => dry_run = true,
            "--apply" => apply = true,
            "--yes" => {}
            "--root" if index + 1 < args.len() => {
                root_count += 1;
                index += 1;
            }
            "--template" if index + 1 < args.len() => index += 1,
            "--root" | "--template" | "--help" | "-h" => invalid = true,
            other if other.starts_with('-') => invalid = true,
            _ => session_count += 1,
        }
        index += 1;
    }
    if !invalid && session_count == 1 && root_count >= 1 && dry_run && !apply {
        CliPersistenceCapability::ReadOnly
    } else {
        CliPersistenceCapability::Writer
    }
}

#[test]
fn classifier_matches_reference_model_across_deterministic_fuzz_corpus() {
    const COMMANDS: [OneShotCommand; 5] = [
        OneShotCommand::Auth,
        OneShotCommand::Transfer,
        OneShotCommand::Doctor,
        OneShotCommand::Tools,
        OneShotCommand::Update,
    ];
    let mut fuzz = DeterministicFuzz(0x6a09_e667_f3bc_c909);
    for case in 0..25_000 {
        let args = fuzz.argv();
        for command in COMMANDS {
            let actual = command.persistence_capability(&args);
            assert_eq!(
                actual,
                model(command, &args),
                "case {case}, command {command:?}, args {args:?}"
            );
            assert_eq!(
                actual,
                command.persistence_capability(&args),
                "classification must be deterministic"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn non_unicode_unix_arguments_are_normalized_without_panicking() {
    use std::os::unix::ffi::OsStringExt;

    let normalized = collect_lossy_cli_args([
        OsString::from("organize"),
        OsString::from_vec(vec![b's', b'p', 0xff, b'1']),
        OsString::from("--root"),
        OsString::from_vec(vec![b'/', 0xfe, b'x']),
        OsString::from("--dry-run"),
    ]);
    assert_eq!(
        OneShotCommand::Transfer.persistence_capability(&normalized),
        CliPersistenceCapability::ReadOnly
    );
    let replaced = normalized
        .iter()
        .find(|arg| arg.contains('\u{fffd}'))
        .expect("invalid bytes must be replaced");
    for keyword in [
        "--apply",
        "--dry-run",
        "--root",
        "--template",
        "--help",
        "-h",
    ] {
        assert_ne!(replaced, keyword);
    }

    let invalid_action = collect_lossy_cli_args([
        OsString::from("review"),
        OsString::from("job"),
        OsString::from_vec(vec![b'a', 0xff, b'c']),
    ]);
    assert_eq!(
        OneShotCommand::Transfer.persistence_capability(&invalid_action),
        CliPersistenceCapability::Writer
    );
}

#[cfg(windows)]
#[test]
fn non_unicode_windows_arguments_are_normalized_without_panicking() {
    use std::os::windows::ffi::OsStringExt;

    let normalized = collect_lossy_cli_args([
        OsString::from("spotify"),
        OsString::from("--client-id"),
        OsString::from_wide(&[0xd800]),
    ]);
    assert_eq!(
        OneShotCommand::Auth.persistence_capability(&normalized),
        CliPersistenceCapability::Writer
    );
    let replaced = normalized
        .iter()
        .find(|arg| arg.contains('\u{fffd}'))
        .expect("unpaired surrogate must be replaced");
    for keyword in ["--client-id", "--status", "--logout", "--help", "-h"] {
        assert_ne!(replaced, keyword);
    }

    let invalid_action = collect_lossy_cli_args([
        OsString::from("review"),
        OsString::from("job"),
        OsString::from_wide(&[0xd800]),
    ]);
    assert_eq!(
        OneShotCommand::Transfer.persistence_capability(&invalid_action),
        CliPersistenceCapability::Writer
    );
}
