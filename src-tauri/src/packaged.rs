//! Roy from the Microsoft Store lives in a package. Windows keeps what such a program writes to
//! AppData and the registry to itself, so a few things have to be done another way there.
//!
//! Everywhere else these functions say "not packaged", and the usual way is taken.

use std::path::PathBuf;

/// The task in store/AppxManifest.xml.
#[cfg(windows)]
const TASK: &str = "RoyAtLogin";

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    use anyhow::bail;
    use windows::{
        ApplicationModel::{
            Activation::ActivationKind, AppInstance, Package, StartupTask, StartupTaskState,
        },
        Data::Xml::Dom::XmlDocument,
        Storage::ApplicationData,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
        core::HSTRING,
    };

    pub fn is_packaged() -> bool {
        Package::Current().is_ok()
    }

    pub fn shared_cache() -> Option<PathBuf> {
        let folder = ApplicationData::Current().ok()?.LocalCacheFolder().ok()?;
        Some(PathBuf::from(folder.Path().ok()?.to_os_string()))
    }

    fn task() -> windows::core::Result<StartupTask> {
        StartupTask::GetAsync(&HSTRING::from(super::TASK))?.join()
    }

    pub fn starts_at_login() -> bool {
        let state = task().and_then(|t| t.State());
        state
            .is_ok_and(|s| s == StartupTaskState::Enabled || s == StartupTaskState::EnabledByPolicy)
    }

    pub fn start_at_login(on: bool) -> anyhow::Result<()> {
        let task = task()?;
        if !on {
            task.Disable()?;
            return Ok(());
        }
        let now = task.RequestEnableAsync()?.join()?;
        if now != StartupTaskState::Enabled && now != StartupTaskState::EnabledByPolicy {
            bail!("Windows does not let Roy start at login");
        }
        Ok(())
    }

    pub fn started_at_login() -> bool {
        let args = AppInstance::GetActivatedEventArgs();
        args.and_then(|a| a.Kind())
            .is_ok_and(|k| k == ActivationKind::StartupTask)
    }

    pub fn notify(title: &str, body: &str) -> anyhow::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(
            "<toast><visual><binding template='ToastGeneric'><text/><text/></binding></visual></toast>",
        ))?;
        // As text, so that a name of a torrent cannot add anything of its own.
        let places = xml.GetElementsByTagName(&HSTRING::from("text"))?;
        for (i, text) in [title, body].into_iter().enumerate() {
            let node = xml.CreateTextNode(&HSTRING::from(text))?;
            places.Item(i as u32)?.AppendChild(&node)?;
        }
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        ToastNotificationManager::CreateToastNotifier()?.Show(&toast)?;
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    pub fn is_packaged() -> bool {
        false
    }
    pub fn shared_cache() -> Option<PathBuf> {
        None
    }
    pub fn starts_at_login() -> bool {
        false
    }
    pub fn start_at_login(_: bool) -> anyhow::Result<()> {
        Ok(())
    }
    pub fn started_at_login() -> bool {
        false
    }
    pub fn notify(_: &str, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Whether this is Roy from the Store. The answer never changes while it runs.
pub fn is_packaged() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ANSWER.get_or_init(imp::is_packaged)
}

/// A folder other programs, such as a player, can see too.
pub fn shared_cache() -> Option<PathBuf> {
    imp::shared_cache()
}

pub fn starts_at_login() -> bool {
    imp::starts_at_login()
}

pub fn start_at_login(on: bool) -> anyhow::Result<()> {
    imp::start_at_login(on)
}

/// Started by Windows together with the computer, and not by the user.
pub fn started_at_login() -> bool {
    is_packaged() && imp::started_at_login()
}

pub fn notify(title: &str, body: &str) -> anyhow::Result<()> {
    imp::notify(title, body)
}
