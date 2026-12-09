use anyhow::{Context, Result, anyhow, bail, ensure};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{Read, Write},
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
    process::Command,
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use windows::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

const REPOSITORY: Option<&str> = option_env!("WINDOW_SWAPPER_GITHUB_REPO");
const RELEASE_VERSION: Option<&str> = option_env!("WINDOW_SWAPPER_RELEASE_VERSION");
const ASSET: &str = "win-swapper-windows-x86_64.exe";
const MAX_ASSET_SIZE: u64 = 64 * 1024 * 1024;
const STAGE_PREFIX: &str = ".windowswapper-update-";
const HELPER: &str = "installer.exe";
const PAYLOAD: &str = "download.exe";
const BACKUP: &str = "previous.exe";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

pub struct Prepared {
    pub version: Version,
    bytes: Vec<u8>,
    digest: String,
}

fn version(tag: &str) -> Result<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).context("GitHub 版本标签不是有效的 SemVer")
}

fn validate_repository(repo: &str) -> Result<()> {
    let (owner, name) = repo
        .split_once('/')
        .context("GitHub 仓库应写成 owner/repo")?;
    ensure!(
        !owner.is_empty()
            && owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && !matches!(name, "" | "." | "..")
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
        "GitHub 仓库地址无效"
    );
    Ok(())
}

fn newer_asset<'a>(
    release: &'a Release,
    current: &Version,
) -> Result<Option<(Version, &'a Asset)>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let latest = version(&release.tag_name)?;
    if !latest.pre.is_empty() || latest.cmp_precedence(current) != Ordering::Greater {
        return Ok(None);
    }
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == ASSET)
        .context("最新 Release 缺少 Windows x64 更新文件")?;
    ensure!(
        (1..=MAX_ASSET_SIZE).contains(&asset.size),
        "GitHub 更新文件大小无效"
    );
    Ok(Some((latest, asset)))
}

fn verify_bytes(bytes: &[u8], digest: &str) -> Result<()> {
    ensure!(bytes.starts_with(b"MZ"), "更新文件不是 Windows 可执行文件");
    ensure!(
        format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(digest),
        "更新文件的 SHA-256 校验失败"
    );
    Ok(())
}

fn fetch(repo: &str, current: &Version) -> Result<Option<Prepared>> {
    validate_repository(repo)?;
    let agent = Agent::new_with_config(
        Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(60)))
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build(),
    );
    let response = agent
        .get(format!(
            "https://api.github.com/repos/{repo}/releases/latest"
        ))
        .header("User-Agent", "WindowSwapper")
        .header("Accept", "application/vnd.github+json")
        .call();
    let mut response = match response {
        Err(ureq::Error::StatusCode(404)) => bail!("GitHub 仓库不可访问或还没有正式 Release。"),
        other => other.context("无法查询 GitHub Release")?,
    };
    let json = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()?;
    let release: Release = serde_json::from_slice(&json).context("GitHub Release 响应格式无效")?;
    let Some((version, asset)) = newer_asset(&release, current)? else {
        return Ok(None);
    };
    let digest = asset
        .digest
        .as_deref()
        .and_then(|hash| hash.strip_prefix("sha256:"))
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("GitHub Release 缺少可用于校验的 SHA-256")?;
    let mut response = agent
        .get(format!(
            "https://github.com/{repo}/releases/download/{}/{ASSET}",
            release.tag_name
        ))
        .call()
        .context("无法下载 GitHub 更新")?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(asset.size)
        .read_to_vec()?;
    ensure!(
        bytes.len() as u64 == asset.size,
        "更新文件大小与 GitHub Release 不符"
    );
    verify_bytes(&bytes, digest)?;
    Ok(Some(Prepared {
        version,
        bytes,
        digest: digest.into(),
    }))
}

#[derive(Default)]
pub struct Checker {
    timer: usize,
    task: Option<JoinHandle<Result<Option<Prepared>>>>,
    pub ready: Option<Prepared>,
    pub manual: bool,
}

impl Checker {
    pub fn start(&mut self, manual: bool) -> Result<()> {
        self.manual |= manual;
        if self.task.is_some() {
            return Ok(());
        }
        let Some(repo) = REPOSITORY else {
            if manual {
                bail!("此构建尚未配置 GitHub 发布仓库。请使用 GitHub Release 发行版。");
            }
            return Ok(());
        };
        let current = version(RELEASE_VERSION.unwrap_or(env!("CARGO_PKG_VERSION")))?;
        self.timer = unsafe { SetTimer(None, 0, 500, None) };
        ensure!(self.timer != 0, "无法启动更新检查");
        match thread::Builder::new()
            .name("update-check".into())
            .spawn(move || fetch(repo, &current))
        {
            Ok(task) => self.task = Some(task),
            Err(error) => {
                self.stop_timer();
                return Err(error).context("无法启动更新检查线程");
            }
        }
        Ok(())
    }

    pub fn in_progress(&self) -> bool {
        self.task.is_some()
    }

    pub fn is_timer(&self, id: usize) -> bool {
        self.timer != 0 && self.timer == id
    }

    pub fn poll(&mut self) -> Option<Result<Option<Prepared>>> {
        if !self.task.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        self.stop_timer();
        let task = self.task.take()?;
        Some(
            task.join()
                .unwrap_or_else(|_| Err(anyhow!("更新检查线程异常结束"))),
        )
    }

    fn stop_timer(&mut self) {
        if self.timer != 0 {
            unsafe {
                let _ = KillTimer(None, self.timer);
            }
            self.timer = 0;
        }
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        self.stop_timer();
    }
}

impl Prepared {
    pub fn install_after_exit(&self) -> Result<()> {
        let exe = env::current_exe()?;
        let parent = exe.parent().context("无法定位程序所在目录")?;
        let name = exe.file_name().context("无法定位程序文件名")?;
        let pid = std::process::id();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let stage = parent.join(format!("{STAGE_PREFIX}{pid}-{nonce}"));
        fs::create_dir(&stage).context("无法在程序目录中准备更新，请确认目录可写")?;
        let result = (|| -> Result<()> {
            fs::File::create_new(stage.join(PAYLOAD))?.write_all(&self.bytes)?;
            let helper = stage.join(HELPER);
            fs::copy(&exe, &helper)?;
            Command::new(&helper)
                .arg("--apply-update")
                .arg(pid.to_string())
                .arg(name)
                .arg(&self.digest)
                .spawn()
                .context("无法启动更新进程")?;
            Ok(())
        })();
        if result.is_err() {
            clean_stage(&stage);
        }
        result
    }
}

fn wait_for_exit(pid: u32) -> Result<()> {
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let _owner = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    match unsafe { WaitForSingleObject(handle, 30_000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => bail!("等待 WindowSwapper 退出超时"),
        _ => Err(windows::core::Error::from_win32().into()),
    }
}

fn stage_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(STAGE_PREFIX))
        .and_then(|suffix| suffix.split_once('-'))
        .is_some_and(|(pid, nonce)| pid.parse::<u32>().is_ok() && nonce.parse::<u128>().is_ok())
}

fn clean_stage(stage: &Path) {
    for file in [HELPER, PAYLOAD, BACKUP] {
        let _ = fs::remove_file(stage.join(file));
    }
    let _ = fs::remove_dir(stage);
}

fn restore(target: &Path, backup: &Path, error: anyhow::Error) -> Result<()> {
    fs::rename(backup, target).with_context(|| {
        format!(
            "更新失败，恢复原文件也失败。备份位于 {}\n{error:#}",
            backup.display()
        )
    })?;
    Err(error.context("更新失败，已恢复原程序"))
}

fn install(stage: &Path, target: &Path, digest: &str) -> Result<()> {
    let payload = stage.join(PAYLOAD);
    let backup = stage.join(BACKUP);
    let mut bytes = Vec::new();
    fs::File::open(&payload)?
        .take(MAX_ASSET_SIZE + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_ASSET_SIZE, "更新文件过大");
    verify_bytes(&bytes, digest)?;
    fs::copy(target, &backup).context("无法备份原程序")?;
    fs::rename(&payload, target).context("无法替换原程序")?;
    let restart = Command::new(target)
        .arg("--cleanup-update")
        .arg(stage.file_name().context("更新目录无效")?)
        .arg(std::process::id().to_string())
        .spawn();
    if let Err(error) = restart {
        return restore(target, &backup, error.into());
    }
    Ok(())
}

pub fn run_installer(args: &[OsString]) -> Result<()> {
    let [pid, name, digest] = args else {
        bail!("更新参数无效");
    };
    let pid: u32 = pid.to_str().context("进程编号无效")?.parse()?;
    let exe = env::current_exe()?;
    let stage = exe.parent().context("更新目录无效")?;
    ensure!(
        exe.file_name() == Some(OsStr::new(HELPER))
            && stage.file_name().is_some_and(stage_name)
            && Path::new(name).file_name() == Some(name.as_os_str()),
        "更新路径无效"
    );
    let target = stage.parent().context("程序目录无效")?.join(name);
    let digest = digest.to_str().context("更新校验值无效")?;
    wait_for_exit(pid)?;
    install(stage, &target, digest)
}

pub fn cleanup_after_install(args: &[OsString]) {
    let [name, pid] = args else {
        return;
    };
    if !stage_name(name) {
        return;
    }
    let Some(pid) = pid.to_str().and_then(|value| value.parse().ok()) else {
        return;
    };
    let stage = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)));
    if let Some(stage) = stage {
        let _ = thread::Builder::new()
            .name("update-cleanup".into())
            .spawn(move || {
                if wait_for_exit(pid).is_ok() {
                    clean_stage(&stage);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_newer_stable_releases_with_the_expected_asset() -> Result<()> {
        let mut release = Release {
            tag_name: "v1.10.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: ASSET.into(),
                size: 100,
                digest: None,
            }],
        };
        let installed = version("1.9.0")?;
        assert!(newer_asset(&release, &installed)?.is_some());
        assert!(newer_asset(&release, &version("1.10.0+local")?)?.is_none());
        assert!(newer_asset(&release, &version("2.0.0")?)?.is_none());
        release.prerelease = true;
        assert!(newer_asset(&release, &installed)?.is_none());
        release.prerelease = false;
        release.tag_name = "v1.10.0-rc.1".into();
        assert!(newer_asset(&release, &installed)?.is_none());
        release.tag_name = "v1.10.0".into();
        release.assets.clear();
        assert!(newer_asset(&release, &installed).is_err());
        Ok(())
    }

    #[test]
    fn verifies_the_executable_and_digest_before_installing() -> Result<()> {
        let good = b"MZ data";
        let digest = format!("{:x}", Sha256::digest(good));
        verify_bytes(good, &digest)?;
        assert!(verify_bytes(b"MZ different data", &digest).is_err());
        assert!(
            verify_bytes(
                b"plain text",
                &format!("{:x}", Sha256::digest(b"plain text"))
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn restores_previous_executable_when_the_update_cannot_launch() -> Result<()> {
        let stage = env::current_dir()?
            .join("target")
            .join(format!("update-test-{}", std::process::id()));
        fs::create_dir_all(&stage)?;
        let target = stage.join("target.exe");
        let previous = b"MZ previous copy";
        let invalid = b"MZ invalid executable";
        let result = (|| -> Result<()> {
            fs::write(&target, previous)?;
            fs::write(stage.join(PAYLOAD), invalid)?;
            let digest = format!("{:x}", Sha256::digest(invalid));
            let error =
                install(&stage, &target, &digest).expect_err("invalid executable must not start");
            assert!(error.to_string().contains("已恢复原程序"), "{error:#}");
            assert_eq!(fs::read(&target)?, previous);
            Ok(())
        })();
        let _ = fs::remove_file(target);
        clean_stage(&stage);
        result
    }
}
