pub const DEFAULT_PROXY: &str = "http://127.0.0.1:7897";
pub const SIGN_IN_ARGUMENT: &str = "--boot";
pub const TRAY_ARGUMENT: &str = "--tray";
const MIGRATE_STARTUP_ARGUMENT: &str = "--migrate-startup";
pub const HELP: &str = "Codex Proxy Launcher

Double-click to open settings. Automatic Codex startup applies at Windows sign-in.

Options:
  --tray       Start the launcher in the notification area.
  --boot       Apply Windows sign-in preferences.
  --launch     Launch Codex once (default proxy: http://127.0.0.1:7897).
  -Proxy URL / --proxy URL
  -AppId ID / --app-id ID
  --restart-running  Force-close running Codex processes before launching.
                     This can interrupt active work. Off by default.
  --self-test  Check arguments without activating an application.
  --help       Show this help.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopMode {
    Interactive,
    SignIn,
    Tray,
}

impl DesktopMode {
    pub fn from_args(args: &[String]) -> Option<Self> {
        match args {
            [] => Some(Self::Interactive),
            [one] if one.eq_ignore_ascii_case(SIGN_IN_ARGUMENT) => Some(Self::SignIn),
            [one] if one.eq_ignore_ascii_case(TRAY_ARGUMENT) => Some(Self::Tray),
            _ => None,
        }
    }

    pub fn open_at_start(self, start_silently: bool) -> bool {
        self == Self::Interactive || (self == Self::SignIn && !start_silently)
    }

    pub fn launch_at_start(self, launch_on_sign_in: bool) -> bool {
        self == Self::SignIn && launch_on_sign_in
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Options {
    pub proxy: String,
    pub app_id: String,
    pub restart_running: bool,
    pub self_test: bool,
    pub help: bool,
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self {
            proxy: DEFAULT_PROXY.into(),
            app_id: String::new(),
            restart_running: false,
            self_test: is_diagnostic(args),
            help: false,
        };
        let mut args = args.iter();
        while let Some(argument) = args.next() {
            match argument.to_ascii_lowercase().as_str() {
                "--launch" | "--self-test" => {}
                "--restart-running" => options.restart_running = true,
                "--help" | "-help" | "/?" => {
                    options.help = true;
                    break;
                }
                "--proxy" | "-proxy" => options.proxy = take_value(&mut args, argument)?,
                "--app-id" | "-appid" => options.app_id = take_value(&mut args, argument)?,
                _ => return Err(format!("Unknown option: {argument}")),
            }
        }
        Ok(options)
    }
}

fn take_value(args: &mut std::slice::Iter<'_, String>, argument: &str) -> Result<String, String> {
    let value = args
        .next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Missing value for {argument}"))?;
    if value.encode_utf16().count() > 2048 {
        return Err("Option value is too long.".into());
    }
    Ok(value.clone())
}

pub fn is_diagnostic(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg.eq_ignore_ascii_case("--self-test"))
}

pub fn is_startup_migration(args: &[String]) -> bool {
    matches!(args, [argument] if argument.eq_ignore_ascii_case(MIGRATE_STARTUP_ARGUMENT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installer_mode_requires_a_single_exact_argument() {
        assert!(is_startup_migration(&["--MIGRATE-STARTUP".into()]));
        assert!(!is_startup_migration(&[
            "--self-test".into(),
            "--migrate-startup".into(),
        ]));
        assert!(!is_startup_migration(&[
            "--proxy".into(),
            "--migrate-startup".into(),
        ]));
    }

    #[test]
    fn only_desktop_modes_can_automatically_open_or_launch_at_login() {
        for mode in [
            DesktopMode::Interactive,
            DesktopMode::SignIn,
            DesktopMode::Tray,
        ] {
            assert_eq!(mode.open_at_start(false), mode != DesktopMode::Tray);
            assert_eq!(mode.open_at_start(true), mode == DesktopMode::Interactive);
            assert_eq!(mode.launch_at_start(true), mode == DesktopMode::SignIn);
            assert!(!mode.launch_at_start(false));
        }
        assert_eq!(
            DesktopMode::from_args(&["--Boot".into()]),
            Some(DesktopMode::SignIn)
        );
        assert_eq!(
            DesktopMode::from_args(&["--TRAY".into(), "--launch".into()]),
            None
        );
    }

    #[test]
    fn arguments_remain_case_insensitive_and_option_values_remain_literal() {
        let args = [
            "--SELF-TEST",
            "-Proxy",
            "one",
            "--proxy",
            "two",
            "-AppId",
            "--restart-running",
        ];
        let options = Options::parse(&args.map(String::from)).unwrap();
        assert_eq!(options.proxy, "two");
        assert_eq!(options.app_id, "--restart-running");
        assert!(options.self_test);
        assert!(!options.restart_running);
        assert!(Options::parse(&["-Proxy".into(), "🙂".repeat(1025)]).is_err());
    }
}
