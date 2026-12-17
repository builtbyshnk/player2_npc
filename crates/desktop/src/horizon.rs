use reqwest::blocking::Client;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const HORIZON_BUILD: &str = "nightly-2026-12-13-7ec3f5b";
pub const HORIZON_REV: &str = "7ec3f5b";
pub const MOD_URL: &str = "https://github.com/builtbyshnk/player2_npc";
pub const MOD_DOWNLOAD_URL: &str =
    "https://github.com/builtbyshnk/player2_npc/releases/latest/download/player2_npc.hmod";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherKind {
    Official,
    Free,
}

impl LauncherKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Official => "Official Horizon",
            Self::Free => "Horizon Free",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLauncher {
    pub kind: LauncherKind,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HorizonInstance {
    pub id: String,
    pub name: String,
    pub home: Option<PathBuf>,
    pub version: Option<String>,
    pub mod_installed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HorizonAccount {
    pub name: String,
    pub selected: bool,
    pub launcher: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HorizonServer {
    pub name: String,
    pub address: String,
    pub launcher: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerPing {
    pub description: String,
    pub online: u32,
    pub max: u32,
    pub icon_path: Option<PathBuf>,
}

pub fn is_compatible_version(version: &str) -> bool {
    version == HORIZON_BUILD
        || version
            .strip_prefix(&format!("native-{HORIZON_REV}-"))
            .is_some_and(|rest| !rest.is_empty())
}

pub fn detect_launchers() -> Vec<DetectedLauncher> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |kind: LauncherKind, path: PathBuf| {
        if !path.is_file() {
            return;
        }
        let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen.insert(key) {
            found.push(DetectedLauncher { kind, path });
        }
    };

    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            push(
                LauncherKind::Official,
                local.join("Programs/Horizon Launcher/horizon-launcher.exe"),
            );
            push(
                LauncherKind::Free,
                local.join("Programs/Horizon Free/horizon-free.exe"),
            );
            push(
                LauncherKind::Free,
                local.join("Programs/Horizon Free/horizon-launcher.exe"),
            );
            push(
                LauncherKind::Free,
                local.join("Programs/horizon-free/horizon-free.exe"),
            );
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            push(
                LauncherKind::Official,
                profile.join("Downloads/horizon-launcher.exe"),
            );
            push(
                LauncherKind::Free,
                profile.join("Downloads/horizon-free.exe"),
            );
        }
        for (kind, name) in [
            (LauncherKind::Official, "horizon-launcher.exe"),
            (LauncherKind::Free, "horizon-free.exe"),
        ] {
            if let Some(path) = find_on_path(name) {
                push(kind, path);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for (kind, name) in [
            (LauncherKind::Official, "horizon-launcher"),
            (LauncherKind::Free, "horizon-free"),
        ] {
            if let Some(path) = find_on_path(name) {
                push(kind, path);
            }
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            push(
                LauncherKind::Official,
                home.join(".local/bin/horizon-launcher"),
            );
            push(LauncherKind::Free, home.join(".local/bin/horizon-free"));
            for dir in ["Applications", "Downloads"] {
                if let Ok(entries) = fs::read_dir(home.join(dir)) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                            continue;
                        };
                        if name.ends_with(".AppImage") {
                            if name.starts_with("horizon-free") {
                                push(LauncherKind::Free, path);
                            } else if name.starts_with("horizon-launcher") {
                                push(LauncherKind::Official, path);
                            }
                        }
                    }
                }
            }
            for (kind, desktop) in [
                (
                    LauncherKind::Official,
                    home.join(".local/share/applications/horizon-launcher.desktop"),
                ),
                (
                    LauncherKind::Free,
                    home.join(".local/share/applications/horizon-free.desktop"),
                ),
            ] {
                if let Some(exec_path) = parse_desktop_exec(&desktop) {
                    push(kind, exec_path);
                }
            }
        }
        for (kind, path) in [
            (LauncherKind::Official, "/usr/local/bin/horizon-launcher"),
            (LauncherKind::Official, "/usr/bin/horizon-launcher"),
            (LauncherKind::Free, "/usr/local/bin/horizon-free"),
            (LauncherKind::Free, "/usr/bin/horizon-free"),
        ] {
            push(kind, PathBuf::from(path));
        }
    }

    found
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(binary))
        .find(|candidate| candidate.is_file())
}

#[cfg(not(target_os = "windows"))]
fn parse_desktop_exec(desktop: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(desktop).ok()?;
    for line in content.lines() {
        let Some(rest) = line.strip_prefix("Exec=") else {
            continue;
        };
        let trimmed = rest.trim();
        let command = if let Some(quoted) = trimmed.strip_prefix('"') {
            quoted.split('"').next()?
        } else {
            trimmed.split_whitespace().next()?
        };
        let path = PathBuf::from(command);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub fn default_launcher_path() -> PathBuf {
    detect_launchers()
        .into_iter()
        .next()
        .map(|launcher| launcher.path)
        .unwrap_or_else(|| {
            #[cfg(target_os = "windows")]
            {
                PathBuf::from("horizon-launcher.exe")
            }
            #[cfg(not(target_os = "windows"))]
            {
                PathBuf::from("horizon-launcher")
            }
        })
}

pub fn scan_instances(launcher: &Path) -> Result<Vec<HorizonInstance>, String> {
    let versions_output = Command::new(launcher)
        .args(["--json", "versions", "--installed"])
        .output()
        .map_err(|_| {
            "Could not run Horizon Launcher. Pick a detected launcher or check the path."
                .to_string()
        })?;
    if !versions_output.status.success() {
        return Err("Horizon Launcher returned an error while checking installed builds.".into());
    }
    let versions: Value = serde_json::from_slice(&versions_output.stdout)
        .map_err(|_| "Could not read the launcher's installed builds.")?;
    let has_compatible = versions["installed"].as_array().is_some_and(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .any(is_compatible_version)
    });
    if !has_compatible {
        return Err(format!(
            "Install {HORIZON_BUILD} in Horizon Launcher first."
        ));
    }

    let list_output = Command::new(launcher)
        .args(["--json", "instance", "list"])
        .output()
        .map_err(|_| "Could not list Horizon instances.")?;
    if !list_output.status.success() {
        return Err("Horizon Launcher returned an error while listing instances.".into());
    }
    let instances: Vec<Value> = serde_json::from_slice(&list_output.stdout)
        .map_err(|_| "Could not read Horizon instances.")?;
    let default_version = versions["selected"].as_str();

    Ok(instances
        .iter()
        .filter(|instance| {
            instance["java"].is_null()
                && instance["version"]
                    .as_str()
                    .or(default_version)
                    .is_some_and(is_compatible_version)
        })
        .filter_map(|instance| {
            let name = instance["name"].as_str()?.to_owned();
            let id = instance["id"].as_str().unwrap_or(&name).to_owned();
            let home = instance["home"].as_str().map(PathBuf::from);
            let mod_installed = home
                .as_ref()
                .is_some_and(|dir| dir.join("horizon-native-mods/player2_npc.hmod").is_file());
            let version = instance["version"]
                .as_str()
                .or(default_version)
                .map(str::to_owned);
            Some(HorizonInstance {
                id,
                name,
                home,
                version,
                mod_installed,
            })
        })
        .collect())
}

pub fn install_mod_to_instance(instance: &HorizonInstance) -> Result<PathBuf, String> {
    let home = instance
        .home
        .as_ref()
        .ok_or_else(|| "Selected instance folder is unavailable.".to_string())?;
    let mods_dir = home.join("horizon-native-mods");
    fs::create_dir_all(&mods_dir)
        .map_err(|_| "Could not create the instance's horizon-native-mods folder.".to_string())?;
    let target = mods_dir.join("player2_npc.hmod");

    if let Some(local) = find_local_hmod() {
        fs::copy(&local, &target)
            .map_err(|_| "Could not copy player2_npc.hmod into the instance.".to_string())?;
        return Ok(target);
    }

    let client = Client::builder()
        .user_agent(concat!("player2-npc/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "Could not initialize download client.".to_string())?;
    let response = client
        .get(MOD_DOWNLOAD_URL)
        .send()
        .map_err(|_| "Could not download player2_npc.hmod from GitHub Releases.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "No published player2_npc.hmod release found yet (HTTP {}). Copy the GitHub link to install from Horizon Mods.",
            response.status().as_u16()
        ));
    }
    let bytes = response
        .bytes()
        .map_err(|_| "Could not read downloaded player2_npc.hmod.".to_string())?;
    fs::write(&target, &bytes)
        .map_err(|_| "Could not write player2_npc.hmod into the instance.".to_string())?;
    Ok(target)
}

fn find_local_hmod() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [
            dir.join("player2_npc.hmod"),
            dir.join("../share/player2_npc/player2_npc.hmod"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let dev = Path::new("mod/target/horizon-mod/player2_npc.hmod");
    dev.is_file().then(|| dev.to_path_buf())
}

pub fn detect_accounts_and_servers(
    launchers: &[DetectedLauncher],
) -> (Vec<HorizonAccount>, Vec<HorizonServer>) {
    let mut accounts = Vec::new();
    let mut servers = Vec::new();
    let mut seen_accounts = HashSet::new();
    let mut seen_servers = HashSet::new();

    for launcher in launchers {
        let label = launcher.kind.label();
        if let Ok(output) = Command::new(&launcher.path)
            .args(["--json", "account"])
            .output()
            && output.status.success()
        {
            for account in parse_accounts_json(&output.stdout, label) {
                if seen_accounts.insert(account.name.to_ascii_lowercase()) {
                    accounts.push(account);
                }
            }
        }
        if let Ok(output) = Command::new(&launcher.path)
            .args(["--json", "multiplayer", "list"])
            .output()
            && output.status.success()
        {
            for server in parse_servers_json(&output.stdout, label) {
                if seen_servers.insert(server.address.to_ascii_lowercase()) {
                    servers.push(server);
                }
            }
        }
    }

    (accounts, servers)
}

fn parse_accounts_json(bytes: &[u8], launcher: &'static str) -> Vec<HorizonAccount> {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in ["accounts", "offline"] {
        if let Some(list) = value.get(key).and_then(Value::as_array) {
            for item in list {
                let Some(name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("username").and_then(Value::as_str))
                    .or_else(|| item.pointer("/profile/name").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let selected = item
                    .get("selected")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                out.push(HorizonAccount {
                    name: name.to_owned(),
                    selected,
                    launcher,
                });
            }
        }
    }
    out.sort_by_key(|a| !a.selected);
    out
}

fn parse_servers_json(bytes: &[u8], launcher: &'static str) -> Vec<HorizonServer> {
    let Ok(list) = serde_json::from_slice::<Vec<Value>>(bytes) else {
        return Vec::new();
    };
    list.into_iter()
        .filter_map(|item| {
            if item.get("official").and_then(Value::as_bool) == Some(true)
                || item.get("builtin").and_then(Value::as_bool) == Some(true)
            {
                return None;
            }
            let address = item.get("address").and_then(Value::as_str)?.trim();
            if address.is_empty() || address.eq_ignore_ascii_case("play.playhorizon.dev") {
                return None;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(address);
            Some(HorizonServer {
                name: name.to_owned(),
                address: address.to_owned(),
                launcher,
            })
        })
        .collect()
}

pub fn ping_minecraft_server(address: &str) -> Option<ServerPing> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};

    let (host, port) = resolve_minecraft_endpoint(address)?;
    let mut addrs = (host.as_str(), port).to_socket_addrs().ok()?;
    let sock_addr = addrs.next()?;
    let mut stream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(2)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut handshake = Vec::new();
    write_varint(&mut handshake, 0x00);
    write_varint(&mut handshake, 769);
    write_varint(&mut handshake, host.len() as i32);
    handshake.extend_from_slice(host.as_bytes());
    handshake.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut handshake, 1);

    let mut packet = Vec::with_capacity(handshake.len() + 5);
    write_varint(&mut packet, handshake.len() as i32);
    packet.extend_from_slice(&handshake);
    stream.write_all(&packet).ok()?;
    stream.write_all(&[0x01, 0x00]).ok()?;
    stream.flush().ok()?;

    let _packet_len = read_varint(&mut stream)?;
    let packet_id = read_varint(&mut stream)?;
    if packet_id != 0x00 {
        return None;
    }
    let json_len = usize::try_from(read_varint(&mut stream)?).ok()?;
    if json_len == 0 || json_len > 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; json_len];
    stream.read_exact(&mut buf).ok()?;
    let payload: Value = serde_json::from_slice(&buf).ok()?;

    let description = extract_motd_text(payload.get("description"));
    let online = payload
        .pointer("/players/online")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let max = payload
        .pointer("/players/max")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let icon_path = payload
        .get("favicon")
        .and_then(Value::as_str)
        .and_then(|data_url| save_server_icon(address, data_url));

    Some(ServerPing {
        description,
        online,
        max,
        icon_path,
    })
}

fn resolve_minecraft_endpoint(address: &str) -> Option<(String, u16)> {
    let trimmed = address.trim();
    if trimmed.is_empty()
        || trimmed.to_ascii_lowercase().starts_with("ws://")
        || trimmed.to_ascii_lowercase().starts_with("wss://")
    {
        return None;
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && !host.contains(']')
        && let Ok(port) = port_str.parse::<u16>()
    {
        return Some((host.to_owned(), port));
    }
    if let Some(srv) = lookup_minecraft_srv(trimmed) {
        return Some(srv);
    }
    Some((trimmed.to_owned(), 25565))
}

fn lookup_minecraft_srv(host: &str) -> Option<(String, u16)> {
    if host.parse::<std::net::IpAddr>().is_ok() || host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let url = format!("https://cloudflare-dns.com/dns-query?name=_minecraft._tcp.{host}&type=SRV");
    let resp = client
        .get(url)
        .header("Accept", "application/dns-json")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = resp.json().ok()?;
    let answers = json.get("Answer")?.as_array()?;
    for answer in answers {
        if answer.get("type").and_then(Value::as_u64) != Some(33) {
            continue;
        }
        let data = answer.get("data")?.as_str()?;
        let parts: Vec<_> = data.split_whitespace().collect();
        if parts.len() == 4
            && let Ok(port) = parts[2].parse::<u16>()
        {
            let target = parts[3].trim_end_matches('.').to_owned();
            if !target.is_empty() {
                return Some((target, port));
            }
        }
    }
    None
}

fn write_varint(out: &mut Vec<u8>, mut value: i32) {
    let mut u = value as u32;
    loop {
        if (u & !0x7f) == 0 {
            out.push(u as u8);
            return;
        }
        out.push(((u & 0x7f) | 0x80) as u8);
        u >>= 7;
        let _ = &mut value;
    }
}

fn read_varint<R: std::io::Read>(reader: &mut R) -> Option<i32> {
    let mut num_read = 0;
    let mut result = 0i32;
    loop {
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte).ok()?;
        let val = (byte[0] & 0x7f) as i32;
        result |= val << (7 * num_read);
        num_read += 1;
        if num_read > 5 {
            return None;
        }
        if (byte[0] & 0x80) == 0 {
            return Some(result);
        }
    }
}

fn extract_motd_text(desc: Option<&Value>) -> String {
    let mut raw = String::new();
    if let Some(value) = desc {
        collect_component_text(value, &mut raw);
    }
    strip_mc_formatting(&raw)
}

fn collect_component_text(value: &Value, out: &mut String) {
    match value {
        Value::String(s) => out.push_str(s),
        Value::Array(items) => {
            for item in items {
                collect_component_text(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
            if let Some(extra) = map.get("extra") {
                collect_component_text(extra, out);
            }
        }
        _ => {}
    }
}

fn strip_mc_formatting(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        out.push(ch);
    }
    out.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn save_server_icon(address: &str, data_url: &str) -> Option<PathBuf> {
    let b64 = data_url.trim().strip_prefix("data:image/png;base64,")?;
    let bytes = decode_base64(b64)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let dir = std::env::temp_dir().join("player2-npc-server-icons");
    fs::create_dir_all(&dir).ok()?;
    let safe_name: String = address
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let path = dir.join(format!("{safe_name}.png"));
    fs::write(&path, &bytes).ok()?;
    Some(path)
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

pub fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let status = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(url).spawn();
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let status = Command::new("xdg-open").arg(url).spawn();

    status
        .map(|_| ())
        .map_err(|_| format!("Could not open {url} in your browser."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exact_and_native_horizon_versions() {
        assert!(is_compatible_version("nightly-2026-12-13-7ec3f5b"));
        assert!(is_compatible_version("native-7ec3f5b-f6c52ddf67ed"));
        assert!(!is_compatible_version("native-7ec3f5b-"));
        assert!(!is_compatible_version("nightly-2026-12-01-abcdef1"));
    }

    #[test]
    fn parses_horizon_accounts_and_servers_json() {
        let accounts_json = br#"{"accounts":[{"username":"Alex","selected":false}],"offline":[{"name":"Steve","selected":true}]}"#;
        let accounts = parse_accounts_json(accounts_json, "Horizon Free");
        assert_eq!(accounts.len(), 2);
        assert_eq!(accounts[0].name, "Steve");
        assert!(accounts[0].selected);
        assert_eq!(accounts[1].name, "Alex");

        let servers_json = br#"[{"name":"Official","address":"play.playhorizon.dev","icon":true},{"name":"Example Server","address":"play.example.com","icon":true}]"#;
        let servers = parse_servers_json(servers_json, "Horizon Free");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].address, "play.example.com");
        assert_eq!(
            strip_mc_formatting("§a§lKaty's YRN World §r§8| §aSurvival\n§7Gather, craft"),
            "Katy's YRN World | Survival · Gather, craft"
        );
    }
}
