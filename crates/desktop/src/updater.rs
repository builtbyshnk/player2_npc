use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/builtbyshnk/player2_npc/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub sha256_url: Option<String>,
    pub release_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    Restarting,
    OpenedReleasePage,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(next), Some(curr)) => next > curr,
        _ => false,
    }
}

fn target_asset_suffix() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some("Setup-x64.exe")
    } else if cfg!(target_os = "linux") {
        Some("linux-x86_64.AppImage")
    } else {
        None
    }
}

fn find_matching_asset<'a>(
    assets: &'a [Value],
    tag: &str,
    suffix: &str,
) -> Option<(&'a str, &'a str)> {
    let versioned = format!("Player2NPC-{tag}-{suffix}");
    let legacy = format!("Player2NPC-{suffix}");
    let matched = assets
        .iter()
        .find(|asset| asset["name"].as_str() == Some(versioned.as_str()))
        .or_else(|| {
            assets.iter().find(|asset| {
                asset["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("Player2NPC-") && name.ends_with(suffix))
            })
        })
        .or_else(|| {
            assets
                .iter()
                .find(|asset| asset["name"].as_str() == Some(legacy.as_str()))
        })?;
    Some((
        matched["name"].as_str()?,
        matched["browser_download_url"].as_str()?,
    ))
}

fn build_client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .user_agent(concat!("player2-npc/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Could not initialize update client: {e}"))
}

pub fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let Some(suffix) = target_asset_suffix() else {
        return Ok(None);
    };
    let client = build_client(Duration::from_secs(12))?;
    let response = client
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| format!("Could not reach GitHub Releases: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Update check failed (HTTP {}).",
            response.status().as_u16()
        ));
    }
    let release: Value = response
        .json()
        .map_err(|_| "Could not parse GitHub Release metadata.".to_string())?;
    if release["draft"].as_bool() == Some(true) {
        return Ok(None);
    }
    let tag = release["tag_name"]
        .as_str()
        .ok_or_else(|| "Release metadata is missing tag_name.".to_string())?;
    if !is_newer(tag, CURRENT_VERSION) {
        return Ok(None);
    }
    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| "Release metadata is missing assets.".to_string())?;
    let (matched_name, download_url) = find_matching_asset(assets, tag, suffix)
        .ok_or_else(|| format!("Release {tag} does not include a {suffix} installer."))?;
    let asset_name = matched_name.to_owned();
    let download_url = download_url.to_owned();
    let sha256_url = assets
        .iter()
        .find(|asset| asset["name"].as_str() == Some("SHA256SUMS"))
        .and_then(|asset| asset["browser_download_url"].as_str())
        .map(str::to_owned);
    let release_url = release["html_url"]
        .as_str()
        .unwrap_or("https://github.com/builtbyshnk/player2_npc/releases/latest")
        .to_owned();
    let version = tag.trim_start_matches(['v', 'V']).to_owned();

    Ok(Some(UpdateInfo {
        version,
        tag: tag.to_owned(),
        asset_name,
        download_url,
        sha256_url,
        release_url,
    }))
}

fn parse_sha256sums(body: &str, asset_name: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == asset_name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            Some(hash.to_ascii_lowercase())
        } else {
            None
        }
    })
}

fn file_sha256_hex(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn download_verified_asset(info: &UpdateInfo, dest: &Path) -> Result<(), String> {
    let client = build_client(Duration::from_secs(180))?;
    let expected_hash = if let Some(sha_url) = &info.sha256_url {
        let resp = client
            .get(sha_url)
            .send()
            .map_err(|e| format!("Could not download SHA256SUMS: {e}"))?;
        if resp.status().is_success() {
            let text = resp
                .text()
                .map_err(|e| format!("Could not read SHA256SUMS: {e}"))?;
            parse_sha256sums(&text, &info.asset_name)
        } else {
            None
        }
    } else {
        None
    };

    let mut resp = client
        .get(&info.download_url)
        .send()
        .map_err(|e| format!("Could not download {}: {e}", info.asset_name))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Failed to download {} (HTTP {}).",
            info.asset_name,
            resp.status().as_u16()
        ));
    }
    let temp = dest.with_extension("part");
    {
        let mut out = File::create(&temp)
            .map_err(|e| format!("Could not create temp installer file: {e}"))?;
        io::copy(&mut resp, &mut out)
            .map_err(|e| format!("Failed writing {}: {e}", info.asset_name))?;
        out.flush()
            .map_err(|e| format!("Failed flushing {}: {e}", info.asset_name))?;
    }
    if let Some(expected) = expected_hash {
        let actual = file_sha256_hex(&temp)
            .map_err(|e| format!("Could not verify downloaded file checksum: {e}"))?;
        if actual != expected {
            let _ = fs::remove_file(&temp);
            return Err("Downloaded update failed SHA-256 checksum verification.".into());
        }
    }
    fs::rename(&temp, dest).map_err(|e| format!("Could not finalize downloaded update: {e}"))?;
    Ok(())
}

pub fn download_and_install(info: &UpdateInfo) -> Result<InstallOutcome, String> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_none() {
        crate::horizon::open_url(&info.release_url)?;
        return Ok(InstallOutcome::OpenedReleasePage);
    }

    let dest =
        std::env::temp_dir().join(format!("player2-npc-{}-{}", info.version, info.asset_name));
    download_verified_asset(info, &dest)?;

    #[cfg(target_os = "windows")]
    {
        launch_windows_nsis_update(&dest)?;
        return Ok(InstallOutcome::Restarting);
    }

    #[cfg(target_os = "linux")]
    {
        launch_linux_appimage_update(&dest)?;
        return Ok(InstallOutcome::Restarting);
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
    {
        let _ = dest;
        crate::horizon::open_url(&info.release_url)?;
        Ok(InstallOutcome::OpenedReleasePage)
    }
}

#[cfg(target_os = "windows")]
fn launch_windows_nsis_update(installer: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Could not locate current executable: {e}"))?;
    let install_dir = current_exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Could not determine installation directory.".to_string())?;
    let pid = std::process::id();

    let esc = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Wait-Process -Id {pid} -Timeout 15 -ErrorAction SilentlyContinue; \
         $proc = Start-Process -FilePath '{inst}' -ArgumentList @('/S', '/D={dir}') -Wait -PassThru; \
         if ($proc.ExitCode -eq 0 -and (Test-Path -LiteralPath '{exe}')) {{ \
             Start-Process -FilePath '{exe}' \
         }}; \
         Remove-Item -LiteralPath '{inst}' -Force -ErrorAction SilentlyContinue",
        inst = esc(installer),
        dir = esc(&install_dir),
        exe = esc(&current_exe),
    );

    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Could not start Windows installer: {e}"))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn replace_appimage_atomically(downloaded: &Path, target: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(downloaded, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("Could not mark updated AppImage executable: {e}"))?;

    if fs::rename(downloaded, target).is_ok() {
        return Ok(());
    }

    // `downloaded` is usually in `/tmp` (a separate mount from `$HOME`), so `rename`
    // fails with EXDEV. Copy into a sibling file on the target filesystem first, then
    // atomically `rename` so we never open the running AppImage for writing (ETXTBSY).
    let parent = target.parent().ok_or_else(|| {
        format!(
            "Could not determine parent directory for {}",
            target.display()
        )
    })?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Player2NPC.AppImage");
    let staged = parent.join(format!(".{name}.update-{}", std::process::id()));

    if let Err(e) = fs::copy(downloaded, &staged) {
        let _ = fs::remove_file(&staged);
        return Err(format!(
            "Could not stage updated AppImage next to {}: {e}",
            target.display()
        ));
    }
    if let Err(e) = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)) {
        let _ = fs::remove_file(&staged);
        return Err(format!("Could not mark staged AppImage executable: {e}"));
    }
    fs::rename(&staged, target).map_err(|e| {
        let _ = fs::remove_file(&staged);
        format!("Could not replace AppImage at {}: {e}", target.display())
    })?;
    let _ = fs::remove_file(downloaded);
    Ok(())
}

#[cfg(target_os = "linux")]
fn launch_linux_appimage_update(downloaded: &Path) -> Result<(), String> {
    let target = PathBuf::from(
        std::env::var_os("APPIMAGE")
            .ok_or_else(|| "APPIMAGE environment variable is not set.".to_string())?,
    );
    replace_appimage_atomically(downloaded, &target)?;
    Command::new(&target)
        .spawn()
        .map_err(|e| format!("Could not relaunch updated AppImage: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_tags_with_semver() {
        assert_eq!(parse_semver("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("0.2.1-beta.1"), Some((0, 2, 1)));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("v0.2.0", "v0.1.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
    }

    #[test]
    fn parses_sha256sums_entries() {
        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Player2NPC-Setup-x64.exe\n\
                    bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *Player2NPC-linux-x86_64.AppImage\n";
        assert_eq!(
            parse_sha256sums(sums, "Player2NPC-Setup-x64.exe").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            parse_sha256sums(sums, "Player2NPC-linux-x86_64.AppImage").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(parse_sha256sums(sums, "missing.exe"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replaces_appimage_atomically_across_directories() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("p2npc-updater-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        let dst_dir = dir.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let downloaded = src_dir.join("new.AppImage");
        let target = dst_dir.join("Player2NPC.AppImage");
        fs::write(&downloaded, b"new-binary").unwrap();
        fs::write(&target, b"old-binary").unwrap();

        replace_appimage_atomically(&downloaded, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new-binary");
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert!(!downloaded.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
