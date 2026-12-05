use serde::{Deserialize, Deserializer, Serialize};
use std::{
    fs::File,
    io::{self, BufReader, Write},
    net::Ipv6Addr,
    path::{Path, PathBuf},
};
use url::{Host, Url};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

fn read_appearance<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Appearance, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(
        match value.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => Appearance::System,
        },
    )
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Settings {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub restart_running: bool,
    #[serde(default, deserialize_with = "read_appearance")]
    pub appearance: Appearance,
    #[serde(default)]
    pub start_silently: bool,
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub launch_codex_on_startup: bool,
}

const fn default_close_to_tray() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 7897,
            restart_running: false,
            appearance: Appearance::System,
            start_silently: false,
            close_to_tray: default_close_to_tray(),
            launch_codex_on_startup: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub host: String,
    pub port: String,
    pub restart_running: bool,
    pub appearance: Appearance,
    pub start_silently: bool,
    pub close_to_tray: bool,
    pub launch_codex_on_startup: bool,
}

impl From<&Settings> for Draft {
    fn from(settings: &Settings) -> Self {
        Self {
            host: settings.host.clone(),
            port: settings.port.to_string(),
            restart_running: settings.restart_running,
            appearance: settings.appearance,
            start_silently: settings.start_silently,
            close_to_tray: settings.close_to_tray,
            launch_codex_on_startup: settings.launch_codex_on_startup,
        }
    }
}

impl Draft {
    pub fn proxy(&self) -> Result<Proxy, Validation> {
        let host = parse_host(self.host.trim());
        let port = parse_port(self.port.trim());
        match (host, port) {
            (Some(host), Some(port)) => Ok(Proxy { host, port }),
            (host, port) => Err(Validation {
                host: host.is_none(),
                port: port.is_none(),
            }),
        }
    }

    pub fn settings_to_save(&self, saved: &Settings) -> Settings {
        let mut next = saved.clone();
        if let Ok(proxy) = self.proxy() {
            next.host = self.host.trim().into();
            next.port = proxy.port;
            next.restart_running = self.restart_running;
        }
        next.appearance = self.appearance;
        next.start_silently = self.start_silently;
        next.close_to_tray = self.close_to_tray;
        next.launch_codex_on_startup = self.launch_codex_on_startup;
        next
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Validation {
    pub host: bool,
    pub port: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Proxy {
    host: Host,
    pub port: u16,
}

impl Proxy {
    pub fn host(&self) -> String {
        match &self.host {
            Host::Ipv6(address) => address.to_string(),
            host => host.to_string(),
        }
    }

    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.authority())
    }
}

fn parse_port(value: &str) -> Option<u16> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u16>().ok().filter(|port| *port != 0)
}

fn parse_host(value: &str) -> Option<Host> {
    if value.is_empty()
        || value.encode_utf16().count() > 255
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || "/\\@?#%".contains(ch))
    {
        return None;
    }
    if value.contains(':') && !value.starts_with('[') {
        return value.parse::<Ipv6Addr>().ok().map(Host::Ipv6);
    }
    let host = Host::parse(value).ok()?;
    // The URL authority must round-trip as a host with no extra URI components.
    Url::parse(&format!("http://{host}/")).ok()?;
    Some(host)
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> (Settings, Option<String>) {
        match File::open(&self.path) {
            Ok(input) => match serde_json::from_reader::<_, Settings>(BufReader::new(input)) {
                Ok(settings) if Draft::from(&settings).proxy().is_ok() => (settings, None),
                Ok(_) => (
                    Settings::default(),
                    Some("本地设置无效，已使用默认设置。".into()),
                ),
                Err(_) => (
                    Settings::default(),
                    Some("无法读取本地设置，已使用默认设置。".into()),
                ),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
            Err(_) => (
                Settings::default(),
                Some("无法读取本地设置，已使用默认设置。".into()),
            ),
        }
    }

    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        let directory = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory)?;
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(staged.as_file_mut(), settings)?;
        staged.write_all(b"\n")?;
        staged.as_file_mut().sync_all()?;
        staged.persist(&self.path).map_err(|error| error.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_json_round_trips_with_compatible_defaults_and_atomic_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"Host":"::1","Port":80,"RestartRunning":true,"Appearance":"Dark"}"#,
        )
        .unwrap();
        let store = Store::new(path.clone());
        let (mut legacy, warning) = store.load();
        assert!(warning.is_none());
        assert_eq!(legacy.appearance, Appearance::Dark);
        assert!(legacy.close_to_tray);
        assert_eq!(
            Draft::from(&legacy).proxy().unwrap().address(),
            "http://[::1]:80"
        );

        legacy.launch_codex_on_startup = true;
        store.save(&legacy).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["Appearance"], "Dark");
        assert_eq!(json["LaunchCodexOnStartup"], true);
        assert_eq!(store.load(), (legacy, None));
        assert_eq!(directory.path().read_dir().unwrap().count(), 1);

        std::fs::write(
            &path,
            r#"{"Host":"proxy.example","Port":8080,"Appearance":"unsupported"}"#,
        )
        .unwrap();
        assert_eq!(store.load().0.appearance, Appearance::System);
        std::fs::write(&path, b"{invalid").unwrap();
        let (fallback, warning) = store.load();
        assert_eq!(fallback, Settings::default());
        assert!(warning.is_some());
    }

    #[test]
    fn invalid_proxy_keeps_last_successful_value_and_saves_launcher_preferences() {
        let previous = Settings::default();
        let mut draft = Draft::from(&previous);
        draft.host = "https://unwanted.example/path".into();
        draft.port = "65536".into();
        draft.start_silently = true;
        draft.restart_running = true;
        let invalid = draft.proxy().unwrap_err();
        assert!(invalid.host && invalid.port);
        let next = draft.settings_to_save(&previous);
        assert_eq!(next.host, previous.host);
        assert_eq!(next.port, previous.port);
        assert_eq!(next.restart_running, previous.restart_running);
        assert!(next.start_silently);
    }

    #[test]
    fn desktop_endpoint_canonicalizes_idn_and_accepts_bracketed_or_bare_ipv6() {
        let mut draft = Draft::from(&Settings::default());
        draft.host = " 例子.测试 ".into();
        assert_eq!(
            draft.proxy().unwrap().address(),
            "http://xn--fsqu00a.xn--0zwm56d:7897"
        );
        draft.host = "[2001:db8::1]".into();
        assert_eq!(draft.proxy().unwrap().host(), "2001:db8::1");
        draft.host = "name:80".into();
        assert!(draft.proxy().unwrap_err().host);
        draft.host = "proxy.local".into();
        draft.port = "+80".into();
        assert!(draft.proxy().unwrap_err().port);
    }
}
