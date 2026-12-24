//! check once per launch, including after switching to a direct download
use super::{FileRequest, Viewer};
use crate::i18n::tr;
use gpui::{App, AppContext, ClipboardItem, Context, PromptButton, PromptLevel, Window};

pub(super) struct Notice {
    manager: &'static str,
    hint: &'static str,
    commands: String,
}

pub(crate) fn check(cx: &mut App) {
    let probe = cx.background_spawn(async { detect() });
    cx.spawn(async move |cx| {
        if let Some(notice) = probe.await
            && let Some(window) = cx.update(|cx| crate::front_window(cx))
        {
            let _ = window.update(cx, |v, w, cx| {
                v.queued.push_back(FileRequest::SourceNotice(notice));
                v.next(w, cx);
            });
        }
    })
    .detach();
}

impl Viewer {
    pub(super) fn show_source_notice(
        &mut self,
        notice: Notice,
        copied: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.showing_source_notice = true;
        if let Some(keys) = &mut self.x11_keys {
            keys.clear();
        }
        let answer = w.prompt(
            PromptLevel::Info,
            &tr("sourceNotice.title").replace("{manager}", notice.manager),
            Some(&format!("{}\n\n{}", tr(notice.hint), notice.commands)),
            &[
                PromptButton::cancel(tr("sourceNotice.later")),
                PromptButton::new(tr(if copied {
                    "sourceNotice.copied"
                } else {
                    "sourceNotice.copy"
                })),
                PromptButton::new(tr("sourceNotice.dismiss")),
                PromptButton::new(tr("sourceNotice.download")),
            ],
            cx,
        );
        cx.spawn_in(w, async move |view, cx| {
            let choice = answer.await;
            let _ = view.update_in(cx, |v, w, cx| {
                match choice {
                    Ok(1) => {
                        v.tab_mut().cancel_copy();
                        cx.write_to_clipboard(ClipboardItem::new_string(notice.commands.clone()));
                        return v.show_source_notice(notice, true, w, cx);
                    }
                    Ok(2) => {
                        if let Err(error) = v.store.dismiss_source_notice() {
                            eprintln!("Unable to save dismissal: {error}");
                            v.message(tr("sourceNotice.saveFailed"), w, cx);
                        }
                    }
                    Ok(3) => {
                        cx.open_url("https://github.com/monoterne/PreviewProMax/releases/latest");
                        return v.show_source_notice(notice, copied, w, cx);
                    }
                    _ => {}
                }
                v.showing_source_notice = false;
                v.next(w, cx);
            });
        })
        .detach();
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Option<Notice> {
    use std::path::PathBuf;
    std::env::var_os("HOMEBREW_PREFIX")
        .map(PathBuf::from)
        .into_iter()
        .chain(["/opt/homebrew".into(), "/usr/local".into()])
        .find_map(|prefix| homebrew(&prefix))
}

#[cfg(any(target_os = "macos", test))]
fn homebrew(prefix: &std::path::Path) -> Option<Notice> {
    let path = prefix.join("Caskroom/preview-pro-max/.metadata/INSTALL_RECEIPT.json");
    let installed = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|receipt| receipt["source"]["tap"] == "monoterne/preview-pro-max");
    let tapped = [prefix.to_owned(), prefix.join("Homebrew")]
        .iter()
        .any(|root| {
            root.join("Library/Taps/monoterne/homebrew-preview-pro-max")
                .is_dir()
        });
    let mut commands = Vec::new();
    if installed {
        commands.push("brew uninstall --cask preview-pro-max");
    }
    if tapped {
        commands.push("brew untap monoterne/preview-pro-max");
    }
    (!commands.is_empty()).then(|| Notice {
        manager: "Homebrew",
        hint: if installed {
            "sourceNotice.cask"
        } else {
            "sourceNotice.tap"
        },
        commands: commands.join("\n"),
    })
}

#[cfg(target_os = "linux")]
fn detect() -> Option<Notice> {
    let id = std::env::var("FLATPAK_ID").ok();
    if id.as_deref() == Some("com.previewpromax.viewer") {
        // the sandbox cannot read the host's remote configuration
        let info = std::fs::read_to_string("/.flatpak-info").unwrap_or_default();
        return sandbox(&info);
    }
    let user = std::env::var_os("FLATPAK_USER_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|dir| dir.join("flatpak")));
    let system = std::env::var_os("FLATPAK_SYSTEM_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "/var/lib/flatpak".into());
    let configured = |dir: std::path::PathBuf| {
        std::fs::read_to_string(dir.join("repo/config")).is_ok_and(|config| project_remote(&config))
    };
    flatpak(user.is_some_and(configured), configured(system))
}

#[cfg(any(target_os = "linux", test))]
fn sandbox(info: &str) -> Option<Notice> {
    let system = info
        .lines()
        .any(|line| line.starts_with("app-path=/var/lib/flatpak/"));
    flatpak(!system, system)
}

#[cfg(any(target_os = "linux", test))]
fn project_remote(config: &str) -> bool {
    let mut project = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            project = line == r#"[remote "preview-pro-max"]"#;
        } else if project
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
        {
            return value.trim().trim_end_matches('/')
                == "https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/repo";
        }
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn flatpak(user: bool, system: bool) -> Option<Notice> {
    // force detaches the remote without accepting an offer to uninstall its apps
    let mut commands = Vec::new();
    if user {
        commands.push("flatpak remote-delete --user --force preview-pro-max");
    }
    if system {
        commands.push("flatpak remote-delete --system --force preview-pro-max");
    }
    (!commands.is_empty()).then(|| Notice {
        manager: "Flatpak",
        hint: "sourceNotice.flatpak",
        commands: commands.join("\n"),
    })
}

#[cfg(windows)]
fn detect() -> Option<Notice> {
    let certificate = windows_registry::LOCAL_MACHINE
        .open(format!(
            r"SOFTWARE\Microsoft\SystemCertificates\TrustedPeople\Certificates\{THUMBPRINT}"
        ))
        .is_ok();
    winget(winget_export().as_deref(), certificate)
}

#[cfg(windows)]
fn winget_export() -> Option<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;

    // use the app execution alias directly, never search the open document's directory
    let exe = dirs::data_local_dir()?.join("Microsoft/WindowsApps/winget.exe");
    let mut child = Command::new(exe)
        .args([
            "source",
            "export",
            "--name",
            "preview-pro-max",
            "--disable-interactivity",
        ])
        .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let Ok(Some(status)) = child.wait_timeout(std::time::Duration::from_secs(5)) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    if !status.success() {
        return None;
    }
    Some(child.wait_with_output().ok()?.stdout)
}

#[cfg(any(windows, test))]
const THUMBPRINT: &str = "132E8E136EF58CC81CE1DD2396909FCF9E4208AC";

#[cfg(any(windows, test))]
fn winget(export: Option<&[u8]>, certificate: bool) -> Option<Notice> {
    let source = export
        .and_then(|data| serde_json::from_slice::<serde_json::Value>(data).ok())
        .is_some_and(|data| {
            data["Name"] == "preview-pro-max"
                && data["Arg"].as_str().is_some_and(|url| {
                    url.trim_end_matches('/')
                        == "https://monoterne.github.io/preview-pro-max-winget"
                })
        });
    let mut commands = Vec::new();
    if source {
        commands.push("winget source remove --name preview-pro-max".to_owned());
    }
    if certificate {
        commands.push(format!(
            r"Remove-Item Cert:\LocalMachine\TrustedPeople\{THUMBPRINT}"
        ));
    }
    (!commands.is_empty()).then(|| Notice {
        manager: "WinGet",
        hint: "sourceNotice.winget",
        commands: commands.join("\r\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        storage::Storage,
        viewer::tests::{mount, wait},
    };
    use gpui::{TestAppContext, px, size};
    use std::fs;

    #[test]
    fn only_a_matching_receipt_offers_to_uninstall_the_cask() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let receipt = root.join("Caskroom/preview-pro-max/.metadata/INSTALL_RECEIPT.json");
        fs::create_dir_all(receipt.parent().unwrap())?;
        for data in ["", r#"{"source":{"tap":"someone/preview-pro-max"}}"#] {
            fs::write(&receipt, data)?;
            assert!(homebrew(root).is_none());
        }
        let tap = root.join("Library/Taps/monoterne/homebrew-preview-pro-max");
        fs::create_dir_all(&tap)?;
        let untap = "brew untap monoterne/preview-pro-max";
        assert_eq!(homebrew(root).unwrap().commands, untap);
        fs::write(
            &receipt,
            r#"{"source":{"tap":"monoterne/preview-pro-max"}}"#,
        )?;
        let uninstall = "brew uninstall --cask preview-pro-max";
        assert_eq!(
            homebrew(root).unwrap().commands,
            format!("{uninstall}\n{untap}")
        );
        fs::remove_dir(tap)?;
        assert_eq!(homebrew(root).unwrap().commands, uninstall);
        Ok(())
    }

    #[test]
    fn flatpak_matches_the_project_remote_and_preserves_installation_scope() {
        let remote = r#"[remote "preview-pro-max"]"#;
        let url = "https://raw.githubusercontent.com/monoterne/preview-pro-max-flatpak/main/repo/";
        assert!(project_remote(&format!("{remote}\nurl={url}\n")));
        assert!(!project_remote(&format!(
            "{remote}\n[remote \"other\"]\nurl={url}"
        )));
        assert!(!project_remote(&format!("{remote}\nurl={url}other")));
        assert!(flatpak(false, false).is_none());
        let user = "flatpak remote-delete --user --force preview-pro-max";
        let system = "flatpak remote-delete --system --force preview-pro-max";
        assert_eq!(
            sandbox("app-path=/home/test/.local/share/flatpak/app/test")
                .unwrap()
                .commands,
            user
        );
        assert_eq!(
            sandbox("[Instance]\napp-path=/var/lib/flatpak/app/test")
                .unwrap()
                .commands,
            system
        );
        assert_eq!(
            flatpak(true, true).unwrap().commands,
            format!("{user}\n{system}")
        );
    }

    #[test]
    fn winget_only_targets_the_original_url_and_publisher_certificate() {
        let source = br#"{"Name":"preview-pro-max","Arg":"https://monoterne.github.io/preview-pro-max-winget/"}"#;
        let other = br#"{"Name":"preview-pro-max","Arg":"https://monoterne.github.io/preview-pro-max-winget-fork"}"#;
        assert!(winget(None, false).is_none());
        assert!(winget(Some(b"no matching source"), false).is_none());
        assert!(winget(Some(other), false).is_none());
        let remove = "winget source remove --name preview-pro-max";
        let cert = r"Remove-Item Cert:\LocalMachine\TrustedPeople\132E8E136EF58CC81CE1DD2396909FCF9E4208AC";
        assert_eq!(winget(Some(source), false).unwrap().commands, remove);
        assert_eq!(winget(Some(other), true).unwrap().commands, cert);
        assert_eq!(
            winget(Some(source), true).unwrap().commands,
            format!("{remove}\r\n{cert}")
        );
    }

    #[gpui::test]
    fn only_explicit_dismissal_survives_relaunch(cx: &mut TestAppContext) {
        let (dir, view, cx) = mount(cx);
        let profile = dir.path().join("profile");
        let commands = flatpak(true, false).unwrap().commands;
        for action in ["later", "copy", "download", "dismiss"] {
            if matches!(action, "later" | "copy") {
                view.update_in(cx, |v, w, cx| {
                    assert!(!v.store.source_notice_dismissed());
                    v.show_source_notice(flatpak(true, false).unwrap(), false, w, cx);
                });
            }
            let (title, detail) = cx.pending_prompt().unwrap();
            assert!(title.contains("Flatpak"));
            assert!(detail.ends_with(&commands));
            cx.simulate_prompt_answer(tr(&format!("sourceNotice.{action}")));
            cx.run_until_parked();
            if action == "copy" {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), commands);
            }
            if action == "download" {
                assert_eq!(
                    cx.opened_url().unwrap(),
                    "https://github.com/monoterne/PreviewProMax/releases/latest"
                );
            }
            assert_eq!(
                cx.has_pending_prompt(),
                matches!(action, "copy" | "download")
            );
            let reopened = Storage::isolated(profile.clone()).unwrap();
            assert_eq!(reopened.source_notice_dismissed(), action == "dismiss");
        }
    }

    #[gpui::test]
    fn keyboard_notice_waits_for_opens_and_resumes_the_queue(cx: &mut TestAppContext) {
        cx.update(crate::chrome::prompt::setup);
        let (dir, view, cx) = mount(cx);
        cx.simulate_resize(size(px(680.), px(440.)));
        let file = dir.path().join("queued.pdf");
        fs::write(&file, crate::smoke::PDF).unwrap();
        for (index, keys) in ["escape", "tab enter tab tab enter"]
            .into_iter()
            .enumerate()
        {
            view.update_in(cx, |v, w, cx| {
                if index == 1 {
                    v.command("darkMode", w, cx);
                }
                v.open_paths(vec![dir.path().join("missing.pdf")], w, cx);
                v.queued
                    .push_back(FileRequest::SourceNotice(flatpak(true, true).unwrap()));
                v.open_paths(vec![file.clone()], w, cx);
                assert!(!v.showing_source_notice);
            });
            wait(&view, cx, "source notice", |v| v.showing_source_notice);
            assert!(cx.update(|w, _| w.has_active_prompt()));
            view.read_with(cx, |v, _| assert_eq!(v.tabs.len(), index + 1));
            for key in keys.split_whitespace() {
                cx.simulate_keystrokes(key);
                cx.simulate_event(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse(key).unwrap(),
                });
            }
            wait(&view, cx, "queued file", |v| v.tabs.len() == index + 2);
            view.read_with(cx, |v, _| {
                assert_eq!(v.store.source_notice_dismissed(), index == 1);
                assert_eq!(v.tab().state.path, file);
            });
        }
    }
}
