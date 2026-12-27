use super::entry::*;
#[test]
fn start_roles_and_verb_set() {
    let root = r"D:\fixture";
    assert_eq!(start(&[], false, false), Ok(Start::Open));
    assert_eq!(
        start(&["--inspect-resident-payload", root], false, false),
        Ok(Start::Inspect(root))
    );
    for verb in MAINTENANCE {
        assert!(start(&[verb, root], true, true).is_ok());
        for (admin, user) in [(false, true), (true, false)] {
            assert_eq!(start(&[verb, root], admin, user), Err(1));
        }
    }
    for path in [
        "",
        "relative",
        r"D:local",
        r"D:\a\..\b",
        "D:/a/./b",
        r"\\?\D:\data",
        r"D:\lpt².dll",
        r"D:\foo:bar",
    ] {
        for verb in ["--inspect-resident-payload", "--prepare"] {
            assert!(start(&[verb, path], true, true).is_err())
        }
    }
    assert!(start(&["--other", root], true, true).is_err());
}
#[test]
fn scheduled_minimal_environment() {
    let mut folders = Environment::new();
    folders.insert("LOCALAPPDATA".into(), r"D:\user".into());
    let inherited = [
        "PATH",
        "TMP",
        "COMSPEC",
        "COR_PROFILER",
        "DOTNET_STARTUP_HOOKS",
        "USERNAME",
    ]
    .map(|k| (k.into(), "bad".into()))
    .into();
    let run = |args: &[&str], admin| {
        scheduled(
            args,
            admin,
            r"C:\Windows",
            r"C:\Windows\System32",
            &folders,
            &inherited,
        )
    };
    for (arg, expected) in [
        ("--scheduled-logon", "--installed-logon"),
        ("--scheduled-open", "--installed-open"),
    ] {
        let task = run(&[arg], true).unwrap();
        assert_eq!((task.image, task.argument), ("RevoCore.exe", expected));
        assert_eq!(task.environment["PATH"], r"C:\Windows\System32;C:\Windows");
        assert_eq!(task.environment["TMP"], r"D:\user\Temp");
        assert_eq!(
            task.environment.iter().filter(|(_, v)| *v == "bad").count(),
            1
        );
        assert!(run(&[arg], false).is_err());
        assert!(run(&[arg, arg], true).is_err());
        assert!(run(&[expected], true).is_err());
    }
    assert_eq!((exit_code(true), exit_code(false)), (0, 1));
}
