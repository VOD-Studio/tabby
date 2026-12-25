//! Periodic subscription checks in the user's session. The manager runs
//! the same one-shot command as a manual `subscriptions update --due`.

use std::{env, fmt::Write as _, fs, io, path::Path, sync::PoisonError};

use super::{
    Action, CoreError, ManagedCore, Store, autostart::word, files::write_private, launchd::xml,
    runner::Cmd, supervisor::Mode,
};
use crate::{config::Dirs, os::Os};

/// The check frequency, not the download interval of any subscription.
const CHECK_SECONDS: u32 = 5 * 60;

/// A user manager need not inherit the terminal's XDG directories or the
/// search path where tabby found mihomo. Pass only what the command uses.
struct UpdateCommand {
    executable: String,
    environment: Vec<(&'static str, String)>,
}

impl UpdateCommand {
    fn current() -> io::Result<Self> {
        let dirs = Dirs::current().ok_or_else(|| io::Error::other("unknown home directory"))?;
        let home = |dir: &Path| {
            dir.parent()
                .and_then(Path::to_str)
                .map(str::to_owned)
                .ok_or_else(|| io::Error::other("invalid XDG directory"))
        };
        let mut environment = vec![
            ("XDG_CONFIG_HOME", home(&dirs.config)?),
            ("XDG_DATA_HOME", home(&dirs.data)?),
        ];
        if let Ok(path) = env::var("PATH") {
            environment.push(("PATH", path));
        }
        let executable = env::current_exe()?
            .into_os_string()
            .into_string()
            .map_err(|_| io::Error::other("invalid tabby executable path"))?;
        Ok(Self {
            executable,
            environment,
        })
    }

    fn service(&self) -> String {
        let mut service = String::from(
            "[Unit]\nDescription=Update due tabby subscriptions\n\n\
             [Service]\nType=oneshot\nStandardOutput=null\nStandardError=journal\n",
        );
        for (key, value) in &self.environment {
            let _ = writeln!(service, "Environment={}", word(&format!("{key}={value}")));
        }
        let _ = writeln!(
            service,
            "ExecStart={} subscriptions update --due",
            word(&self.executable)
        );
        service
    }

    fn plist(&self, label: &str) -> String {
        let mut environment = String::new();
        for (key, value) in &self.environment {
            let _ = writeln!(
                environment,
                "\t\t<key>{key}</key><string>{}</string>",
                xml(value)
            );
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key><string>{}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{}</string>\n\
             \t\t<string>subscriptions</string>\n\
             \t\t<string>update</string>\n\
             \t\t<string>--due</string>\n\
             \t</array>\n\
             \t<key>EnvironmentVariables</key>\n\
             \t<dict>\n{environment}\t</dict>\n\
             \t<key>RunAtLoad</key><true/>\n\
             \t<key>StartInterval</key><integer>{CHECK_SECONDS}</integer>\n\
             </dict>\n\
             </plist>\n",
            xml(label),
            xml(&self.executable),
        )
    }
}

fn timer() -> String {
    format!(
        "[Unit]\nDescription=Check tabby subscriptions for updates\n\n\
         [Timer]\nOnActiveSec=1min\nOnUnitInactiveSec={CHECK_SECONDS}s\nAccuracySec=15s\n\n\
         [Install]\nWantedBy=timers.target\n"
    )
}

fn job_io(err: io::Error) -> CoreError {
    CoreError::io("cannot configure background subscription updates", err)
}

fn remove(path: &Path) -> Result<(), CoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(job_io(err)),
    }
}

impl ManagedCore {
    /// This job has its own name and lifetime, independent of login start.
    fn schedule_name(&self) -> String {
        let extension = match self.os {
            Os::Linux => "timer",
            Os::Macos => "plist",
        };
        format!("{}-subscriptions.{extension}", self.state.unit)
    }

    /// The switch is on by default, even before the first URL is imported.
    pub fn background_updates_enabled(&self) -> bool {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .background_updates
    }

    pub fn background_updates_installed(&self) -> bool {
        self.unit_dir
            .as_ref()
            .is_some_and(|dir| dir.join(self.schedule_name()).is_file())
    }

    /// Reconcile existing subscriptions at managed startup, including
    /// installations from before the timer was enabled by default.
    pub async fn sync_background_updates(&self) -> Result<(), CoreError> {
        let _guard = self.lock_current().await?;
        self.sync_schedule_for(&self.subscriptions()?).await
    }

    /// Called under the writer lock, after committing a subscription change.
    /// A session without a service manager still has the TUI's own timer.
    pub(super) async fn sync_schedule_for(&self, store: &Store) -> Result<(), CoreError> {
        let needed = self.background_updates_enabled() && store.has_automatic_urls();
        if needed != self.background_updates_installed() && self.supports_session_jobs().await {
            self.set_update_job(needed).await?;
        }
        Ok(())
    }

    /// Save the choice even when no job is installed. Do not regenerate
    /// mihomo's configuration: this setting belongs to tabby alone.
    fn save_background_preference(&self, on: bool) -> Result<(), CoreError> {
        let mut settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        if settings.background_updates != on {
            settings.background_updates = on;
            if let Err(err) = settings.save(&self.paths.settings()) {
                settings.background_updates = !on;
                return Err(CoreError::io("cannot write settings.toml", err));
            }
        }
        Ok(())
    }

    pub async fn set_background_updates(&self, on: bool) -> Result<(), CoreError> {
        let _guard = self.lock_current().await?;
        if !self.supports_session_jobs().await {
            return Err(CoreError::NeedsServiceManager);
        }
        let previous = self.background_updates_enabled();
        let needed = on && self.subscriptions()?.has_automatic_urls();
        self.save_background_preference(on)?;
        if let Err(err) = self.set_update_job(needed).await {
            self.save_background_preference(previous)?;
            return Err(err);
        }
        Ok(())
    }

    async fn set_update_job(&self, on: bool) -> Result<(), CoreError> {
        let dir = self
            .unit_dir
            .as_ref()
            .ok_or(CoreError::NeedsServiceManager)?;
        let name = self.schedule_name();
        let path = dir.join(&name);
        match self.mode().await {
            Mode::Fallback => Err(CoreError::NeedsServiceManager),
            _ if path.try_exists().map_err(job_io)? == on => Ok(()),
            Mode::Systemd => self.set_update_timer(&path, &name, on).await,
            Mode::Launchd(uid) => {
                let label = format!("{}-subscriptions", self.state.unit);
                if !on {
                    self.unload_job(&format!("gui/{uid}/{label}"), Action::Schedule)
                        .await?;
                    return remove(&path);
                }
                let job = UpdateCommand::current().map_err(job_io)?;
                write_private(&path, &job.plist(&label)).map_err(job_io)?;
                if let Err(err) = self.bootstrap(uid, &path, Action::Schedule).await {
                    remove(&path)?;
                    return Err(err);
                }
                Ok(())
            }
        }
    }

    async fn set_update_timer(&self, path: &Path, name: &str, on: bool) -> Result<(), CoreError> {
        let service = path.with_extension("service");
        let switch = |verb: &str| Cmd::new("systemctl", ["--user", verb, "--now", name]);
        if on {
            let job = UpdateCommand::current().map_err(job_io)?;
            write_private(&service, &job.service()).map_err(job_io)?;
            if let Err(err) = write_private(path, &timer()) {
                remove(&service)?;
                return Err(job_io(err));
            }
            // enable reloads the manager. It can have created the login
            // link even if starting the timer failed.
            if let Err(err) = self.exec_checked(Action::Schedule, switch("enable")).await {
                if let Err(cleanup) = self.exec_checked(Action::Schedule, switch("disable")).await {
                    tracing::warn!("cannot roll back {name}: {cleanup}");
                }
                remove(path)?;
                remove(&service)?;
                return Err(err);
            }
        } else {
            self.exec_checked(Action::Schedule, switch("disable"))
                .await?;
            remove(&service)?;
            remove(path)?;
            self.exec_checked(
                Action::Schedule,
                Cmd::new("systemctl", ["--user", "daemon-reload"]),
            )
            .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::core::testing::{Recorder, UNIT, answer, core_at, free_port, scratch, units_of};

    #[test]
    fn the_manager_gets_literal_paths_even_with_spaces_and_special_characters() {
        let job = UpdateCommand {
            executable: "/My Apps/50% & \"more\"/tabby".to_owned(),
            environment: vec![("XDG_DATA_HOME", "/my data/100% & <more>\nnext".to_owned())],
        };
        let unit = job.service();
        assert!(unit.contains(
            "ExecStart=\"/My Apps/50%% & \\\"more\\\"/tabby\" subscriptions update --due\n"
        ));
        assert!(unit.contains("Environment=\"XDG_DATA_HOME=/my data/100%% & <more>\\nnext\"\n"));
        let plist = job.plist("test");
        assert!(plist.contains("<string>/My Apps/50% &amp; &quot;more&quot;/tabby</string>"));
        assert!(plist.contains("<string>/my data/100% &amp; &lt;more&gt;\nnext</string>"));
    }

    #[tokio::test]
    async fn the_timer_follows_the_first_and_last_automatic_url_but_a_global_opt_out_wins() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let dir = scratch("subscription-schedule-lifecycle");
        let recorder = Recorder::new(|_| answer(0, ""));
        let port = free_port();
        let core = core_at(&dir, port, &recorder, true);
        let yaml = "proxies: []\nrules:\n  - MATCH,DIRECT\n";
        let file = dir.join("local.yaml");
        fs::write(&file, yaml).unwrap();
        core.import_file(&file, None).await.unwrap();
        assert!(core.background_updates_enabled() && !core.background_updates_installed());

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(yaml))
            .mount(&server)
            .await;
        let url = server.uri();
        let first = core.import_url(&url, None, |_| {}).await.unwrap();
        let id = &first.store.subscriptions[1].id;
        assert!(core.background_updates_installed());
        let second = core.import_url(&url, None, |_| {}).await.unwrap();
        core.set_auto_update(id, false).await.unwrap();
        assert!(core.background_updates_installed());
        core.remove(&second.store.subscriptions[2].id)
            .await
            .unwrap();
        assert!(!core.background_updates_installed());
        core.set_auto_update(id, true).await.unwrap();
        assert!(core.background_updates_installed());

        // A different session opts out while the timer is idle. Neither
        // importing nor toggling a URL in the first session may undo it.
        core.set_auto_update(id, false).await.unwrap();
        let other = core_at(&dir, port, &recorder, true);
        other.set_background_updates(false).await.unwrap();
        core.set_auto_update(id, true).await.unwrap();
        core.import_url(&url, None, |_| {}).await.unwrap();
        let reopened = core_at(&dir, port, &recorder, true);
        reopened.sync_background_updates().await.unwrap();
        assert!(!reopened.background_updates_enabled() && !reopened.background_updates_installed());
        reopened.set_background_updates(true).await.unwrap();
        assert!(reopened.background_updates_installed());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_timer_survives_reopening_and_removing_it_leaves_login_start_alone() {
        let dir = scratch("subscription-timer");
        let recorder = Recorder::new(|_| answer(0, ""));
        let port = free_port();
        let core = core_at(&dir, port, &recorder, true);
        let login = core.unit_path().unwrap();
        write_private(&login, "kernel").unwrap();
        crate::core::testing::existing_url(&dir);
        write_private(&core.paths.settings(), "mixed-port = 17891\n").unwrap();
        core.sync_background_updates().await.unwrap();
        drop(core);

        let reopened = core_at(&dir, port, &recorder, true);
        assert!(reopened.background_updates_installed());
        reopened.sync_background_updates().await.unwrap();
        let name = format!("{UNIT}-subscriptions.timer");
        let timer = dir.join("units").join(&name);
        let service = timer.with_extension("service");
        let check = fs::read_to_string(&timer).unwrap();
        assert!(check.contains("OnUnitInactiveSec=") && check.contains("WantedBy=timers.target"));
        let command = fs::read_to_string(&service).unwrap();
        assert!(command.contains("Type=oneshot"));
        assert!(command.contains(" subscriptions update --due\n"));
        assert!(!command.contains(crate::core::testing::SECRET));

        reopened.set_background_updates(false).await.unwrap();
        reopened.set_background_updates(false).await.unwrap();
        core_at(&dir, port, &recorder, true)
            .sync_background_updates()
            .await
            .unwrap();
        assert!(!timer.exists() && !service.exists());
        assert_eq!(reopened.settings().mixed_port, 17891);
        assert_eq!(fs::read_to_string(login).unwrap(), "kernel");
        assert_eq!(
            units_of(&recorder),
            [
                format!("enable --now {name}"),
                format!("disable --now {name}"),
                "daemon-reload".to_owned(),
            ]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn failed_enable_rolls_back_but_failed_disable_keeps_the_installed_files() {
        let dir = scratch("subscription-timer-error");
        let fail_once = AtomicBool::new(true);
        let recorder = Recorder::new(move |cmd| {
            let fail = match cmd.args.get(1).map(String::as_str) {
                Some("enable") => fail_once.swap(false, Ordering::Relaxed),
                Some("disable") => true,
                _ => false,
            };
            answer(i32::from(fail), "")
        });
        let core = core_at(&dir, free_port(), &recorder, true);
        let service = dir.join(format!("units/{UNIT}-subscriptions.service"));
        crate::core::testing::existing_url(&dir);
        core.set_background_updates(false).await.unwrap();
        assert!(core.set_background_updates(true).await.is_err());
        core.sync_background_updates().await.unwrap();
        assert!(
            !core.background_updates_enabled()
                && !core.background_updates_installed()
                && !service.exists()
        );
        core.set_background_updates(true).await.unwrap();
        assert!(core.set_background_updates(false).await.is_err());
        core.sync_background_updates().await.unwrap();
        assert!(
            core.background_updates_enabled()
                && core.background_updates_installed()
                && service.exists()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_launch_agent_runs_periodically_and_only_its_own_job_is_unloaded() {
        let dir = scratch("subscription-launch-agent");
        let loaded = AtomicBool::new(false);
        let recorder = Recorder::new(move |cmd| match cmd.args.first().map(String::as_str) {
            Some("-u") => answer(0, "501\n"),
            Some("print") if cmd.args[1] == "gui/501" || loaded.load(Ordering::Relaxed) => {
                answer(0, "loaded")
            }
            Some("bootstrap") => {
                loaded.store(true, Ordering::Relaxed);
                answer(0, "")
            }
            Some("bootout") => {
                loaded.store(false, Ordering::Relaxed);
                answer(0, "")
            }
            _ => answer(113, ""),
        });
        let mut core = core_at(&dir, free_port(), &recorder, false);
        core.os = Os::Macos;
        crate::core::testing::existing_url(&dir);
        core.sync_background_updates().await.unwrap();
        let label = format!("{UNIT}-subscriptions");
        let path = dir.join(format!("units/{label}.plist"));
        let plist = fs::read_to_string(&path).unwrap();
        assert!(plist.contains(&format!("<key>Label</key><string>{label}</string>")));
        assert!(plist.contains("<key>StartInterval</key>") && !plist.contains("KeepAlive"));
        for arg in ["subscriptions", "update", "--due"] {
            assert!(plist.contains(&format!("<string>{arg}</string>")));
        }
        assert!(!core.login_start_enabled());
        core.set_background_updates(false).await.unwrap();
        let actions: Vec<_> = recorder
            .runs("launchctl")
            .into_iter()
            .filter(|cmd| !cmd.starts_with("print "))
            .collect();
        assert_eq!(
            actions,
            [
                format!("bootstrap gui/501 {}", path.display()),
                format!("bootout gui/501/{label}"),
            ]
        );
        assert!(!path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn no_schedule_is_left_after_a_missing_manager_or_a_refused_bootstrap() {
        let dir = scratch("subscription-no-manager");
        let offline = Recorder::new(|_| answer(1, ""));
        let core = core_at(&dir, free_port(), &offline, false);
        crate::core::testing::existing_url(&dir);
        core.sync_background_updates().await.unwrap();
        assert!(!core.background_updates_installed());
        assert!(matches!(
            core.set_background_updates(true).await,
            Err(CoreError::NeedsServiceManager)
        ));
        assert!(!dir.join("units").exists());

        let refuses = Recorder::new(|cmd| match cmd.args.first().map(String::as_str) {
            Some("-u") => answer(0, "501\n"),
            Some("print") => answer(0, ""),
            _ => answer(1, ""),
        });
        let mut mac = core_at(&dir, free_port(), &refuses, false);
        mac.os = Os::Macos;
        assert!(matches!(
            mac.set_background_updates(true).await,
            Err(CoreError::Command {
                action: Action::Schedule,
                ..
            })
        ));
        assert!(!mac.background_updates_installed());
        fs::remove_dir_all(dir).unwrap();
    }
}
