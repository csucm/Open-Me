use std::collections::BTreeMap;

#[derive(Debug, PartialEq)]
pub enum Start<'a> {
    Open,
    Inspect(&'a str),
    Maintenance { verb: &'a str, root: &'a str },
}
pub const MAINTENANCE: [&str; 11] = [
    "--prepare",
    "--begin-upgrade",
    "--require-stopped",
    "--register",
    "--validate-resident-payload",
    "--retire-legacy-console",
    "--commit-upgrade",
    "--migrate-legacy-logon",
    "--restore-upgrade",
    "--check-uninstall",
    "--remove",
];
pub fn start<'a>(
    args: &[&'a str],
    administrator: bool,
    interactive: bool,
) -> Result<Start<'a>, u8> {
    match args {
        [] => Ok(Start::Open),
        ["--inspect-resident-payload", path] if super::absolute(path) => Ok(Start::Inspect(path)),
        [verb, root]
            if administrator
                && interactive
                && MAINTENANCE.contains(verb)
                && super::absolute(root) =>
        {
            Ok(Start::Maintenance { verb, root })
        }
        _ => Err(1),
    }
}

pub type Environment = BTreeMap<String, String>;
pub struct Task {
    pub image: &'static str,
    pub argument: &'static str,
    pub environment: Environment,
}
pub fn exit_code(accepted_and_completed: bool) -> u8 {
    u8::from(!accepted_and_completed)
}

// windows/system and known folders are trusted system observations, never read from inherited.
pub fn scheduled(
    args: &[&str],
    administrator: bool,
    windows: &str,
    system: &str,
    folders: &Environment,
    inherited: &Environment,
) -> Result<Task, u8> {
    let argument = match args {
        ["--scheduled-logon"] => "--installed-logon",
        ["--scheduled-open"] => "--installed-open",
        _ => return Err(1),
    };
    if !administrator
        || [windows, system]
            .iter()
            .any(|s| !super::absolute(s) || s.contains(';'))
    {
        return Err(1);
    }
    let mut env = Environment::from([
        ("SYSTEMROOT".into(), windows.into()),
        ("WINDIR".into(), windows.into()),
        ("PATH".into(), format!("{system};{windows}")),
        ("COMSPEC".into(), format!(r"{system}\cmd.exe")),
    ]);
    for key in [
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "USERPROFILE",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
    ] {
        if let Some(value) = folders.get(key) {
            if !super::absolute(value) {
                return Err(1);
            }
            env.insert(key.into(), value.clone());
            if key == "LOCALAPPDATA" {
                for name in ["TEMP", "TMP"] {
                    env.insert(name.into(), format!(r"{value}\Temp"));
                }
            }
        }
    }
    for key in [
        "COMPUTERNAME",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
        "NUMBER_OF_PROCESSORS",
        "USERNAME",
        "USERDOMAIN",
    ] {
        if let Some(v) = inherited
            .get(key)
            .filter(|v| !v.is_empty() && !v.contains('\0') && v.encode_utf16().count() < 32768)
        {
            env.insert(key.into(), v.clone());
        }
    }
    Ok(Task {
        image: "RevoCore.exe",
        argument,
        environment: env,
    })
}
