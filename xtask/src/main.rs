mod icons;
mod notices;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::env::{self, consts::OS};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

const APP: &str = "preview-pro-max";

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let usage =
        "Use cargo xtask dist [legacy|adaptive], test-native [binary], icons or vendor-notices";
    ensure!(args.len() <= 2, usage);
    let arg = args.get(1);
    match args.first().and_then(|s| s.to_str()) {
        Some("dist") => {
            if let Some(icon) = arg {
                ensure!(
                    OS == "macos" && (icon == "legacy" || icon == "adaptive"),
                    usage
                );
            }
            dist(arg.map(|s| s.as_os_str()))
        }
        Some("test-native") => test_native(arg.map(Path::new)),
        Some("icons") if arg.is_none() => {
            icons::generate(&metadata()?.workspace_root.join("packaging/icons"))
        }
        Some("vendor-notices") if arg.is_none() => {
            let meta = metadata()?;
            fs::write(
                meta.workspace_root.join(notices::SAVED),
                notices::native(&meta.packages)?,
            )?;
            Ok(())
        }
        _ => bail!(usage),
    }
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("Running {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} failed with {status}");
    Ok(())
}

fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd.stderr(Stdio::inherit()).output()?;
    ensure!(
        result.status.success(),
        "{cmd:?} failed with {}",
        result.status
    );
    Ok(String::from_utf8(result.stdout)?)
}

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<notices::Package>,
}

fn metadata() -> Result<Metadata> {
    let rustc = output(Command::new("rustc").arg("-vV"))?;
    let host = rustc
        .lines()
        .find_map(|s| s.strip_prefix("host: "))
        .context("Missing Rust host")?;
    let json = output(Command::new("cargo").args([
        "metadata",
        "--locked",
        "--format-version=1",
        "--filter-platform",
        host,
    ]))?;
    Ok(serde_json::from_str(&json)?)
}

// Cargo puts xtask and the viewer under the same target triple. Metadata
// reports only the root, even when build.target selects a subdirectory.
fn release_dir() -> Result<PathBuf> {
    let exe = env::current_exe()?;
    let profile = exe.parent().context("Missing Cargo profile directory")?;
    Ok(profile.with_file_name("release"))
}

fn executable(release: &Path) -> PathBuf {
    release.join(APP).with_extension(env::consts::EXE_EXTENSION)
}

fn dist(icon: Option<&OsStr>) -> Result<()> {
    let meta = metadata()?;
    env::set_current_dir(&meta.workspace_root)?;
    let version = &meta
        .packages
        .iter()
        .find(|p| p.name == APP)
        .context("Missing viewer package")?
        .version;
    let release = release_dir()?;
    fs::create_dir_all(&release)?;
    let notices = release.join("THIRD-PARTY.txt.gz");
    notices::write(&notices, &meta)?;
    let mut cargo = Command::new("cargo");
    if OS == "windows" {
        cargo.env("PPM_NOTICES", &notices);
    }
    run(cargo.args(["build", "--release", "--locked", "--bin", APP]))?;
    let binary = executable(&release);
    println!("Executable {} bytes", binary.metadata()?.len());
    match OS {
        "macos" => run(Command::new("bash")
            .arg("packaging/mac.sh")
            .arg(release)
            .arg(version)
            .args(icon)),
        "linux" => run(Command::new("bash")
            .arg("packaging/linux/build.sh")
            .arg(release)
            .arg(version)),
        "windows" => windows(&release, version, &binary, &notices),
        _ => bail!("Unsupported package host {OS}"),
    }
}

fn windows(release: &Path, version: &str, binary: &Path, notices: &Path) -> Result<()> {
    let (arch, suffix) = match env::consts::ARCH {
        "x86_64" if cfg!(target_env = "msvc") => ("x64", ""),
        "aarch64" if cfg!(target_env = "msvc") => ("arm64", "-arm64"),
        _ => bail!("Use an x64 or ARM64 Windows MSVC toolchain"),
    };
    let dir = release.join("bundle/windows");
    fs::create_dir_all(&dir)?;
    fs::copy(
        binary,
        dir.join(format!("PreviewProMax{suffix}-portable.exe")),
    )?;
    for file in ["LICENSE", "NOTICE", "LICENSE-APACHE", "LICENSE-BSD"] {
        fs::copy(file, dir.join(file))?;
    }
    fs::copy(notices, dir.join("THIRD-PARTY.txt.gz"))?;
    let installer = dir.join(format!("Preview_Pro_Max_{version}_{arch}-setup.exe"));
    // Prefer the pinned NSIS supplied on PATH by the Windows build job.
    let compiler = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("makensis.exe"))
        .chain(
            env::var_os("ProgramFiles(x86)")
                .map(|dir| PathBuf::from(dir).join("NSIS/makensis.exe")),
        )
        .find(|file| file.is_file())
        .context("Install NSIS or add makensis.exe to PATH")?;
    run(Command::new(compiler)
        .arg("/V2")
        .arg(format!("/DVERSION={version}"))
        .arg(format!("/DBINARY={}", binary.display()))
        .arg(format!("/DNOTICES={}", notices.display()))
        .arg(format!("/DINSTALLER={}", installer.display()))
        .arg("packaging/windows.nsi"))?;
    println!(
        "{} {} bytes",
        installer.display(),
        installer.metadata()?.len()
    );
    Ok(())
}

fn test_native(path: Option<&Path>) -> Result<()> {
    let binary = match path {
        Some(path) => path.to_owned(),
        None => {
            let meta = metadata()?;
            env::set_current_dir(&meta.workspace_root)?;
            executable(&release_dir()?)
        }
    };
    let profile = tempfile::tempdir()?;
    let marker = profile.path().join("ui-passed");
    for test in ["--smoke-test", "--ui-test"] {
        // Use the same app bundle as cargo run for an unpackaged Mac UI test.
        let mut cmd = if test == "--ui-test" && OS == "macos" && path.is_none() {
            let mut runner = Command::new("packaging/run-mac.sh");
            runner.arg(&binary);
            runner
        } else {
            Command::new(&binary)
        };
        cmd.env("PPM_PROFILE_DIR", profile.path()).arg(test);
        if test == "--ui-test" {
            cmd.arg(&marker);
        }
        let mut child = cmd.spawn().with_context(|| format!("Running {cmd:?}"))?;
        let Some(status) = child.wait_timeout(Duration::from_secs(90))? else {
            let _ = child.kill();
            child.wait()?;
            bail!("{test} timed out");
        };
        ensure!(status.success(), "{test} failed with {status}");
    }
    ensure!(
        fs::read_to_string(marker)
            .context("Missing native UI test result")?
            .trim()
            == "ok",
        "Native UI test did not finish"
    );
    Ok(())
}
