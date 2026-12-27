use openme_protocol::Checked;
#[derive(Debug, PartialEq, Eq)]
pub enum Entry<'a> {
    Candidate,
    Logon,
    Open,
    Stop,
    Inspect(&'a str),
}

fn local(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'/' | b'\\')
        && path[3..].split(['\\', '/']).all(|s| {
            let stem = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
            !s.is_empty()
                && !s.ends_with([' ', '.'])
                && !s
                    .chars()
                    .any(|c| c.is_control() || r#"<>:"|?*"#.contains(c))
                && !matches!(
                    stem.as_str(),
                    "NUL" | "AUX" | "CON" | "PRN" | "CONIN$" | "CONOUT$"
                )
                && !stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        })
}
pub fn parse<'a>(args: &[&'a str]) -> Checked<Entry<'a>> {
    match args {
        ["--candidate"] => Ok(Entry::Candidate),
        ["--installed-logon"] => Ok(Entry::Logon),
        ["--installed-open"] => Ok(Entry::Open),
        ["--candidate", "--stop"] => Ok(Entry::Stop),
        ["--inspect-payload", dir] if local(dir) => Ok(Entry::Inspect(dir)),
        _ => Err("invalid arguments"),
    }
}
#[test]
fn closed_cli() {
    for (arg, entry) in [
        ("--candidate", Entry::Candidate),
        ("--installed-logon", Entry::Logon),
        ("--installed-open", Entry::Open),
    ] {
        assert_eq!(parse(&[arg]), Ok(entry));
        if arg != "--candidate" {
            assert!(parse(&[arg, "--stop"]).is_err());
        }
    }
    assert_eq!(parse(&["--candidate", "--stop"]), Ok(Entry::Stop));
    for v in [
        &["--stop"][..],
        &["--stop", "--candidate"],
        &["--candidate", "--candidate"],
    ] {
        assert!(parse(v).is_err());
    }
    for dir in [
        "relative",
        r"..\x",
        r"C:\a\..\b",
        r"C:\a\.\b",
        r"C:\NUL.log",
        r"C:\Com¹",
        r"C:\x:stream",
        r"\\host\share",
        r"\\?\C:\x",
        "C:/x. ",
        "C:/",
    ] {
        assert!(parse(&["--inspect-payload", dir]).is_err());
    }
    assert!(parse(&[]).is_err() && parse(&["--tag=foo"]).is_err());
    assert_eq!(
        parse(&["--inspect-payload", "D:/fixture"]),
        Ok(Entry::Inspect("D:/fixture"))
    );
}
