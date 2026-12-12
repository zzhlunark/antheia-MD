use super::{Job, Workbench};

impl Workbench {
    pub(super) fn schedule_startup_update(&mut self) {
        #[cfg(windows)]
        if self.settings.auto_update {
            self.schedule_auto_update();
            return;
        }
        self.schedule_version_check();
    }

    fn schedule_version_check(&mut self) {
        #[cfg(windows)]
        if !self.settings.check_updates || self.update_check_started {
            return;
        }
        #[cfg(not(windows))]
        if !self.settings.check_updates {
            return;
        }
        #[cfg(windows)]
        {
            self.update_check_started = true;
        }
        let post = self.post();
        std::thread::spawn(move || {
            let result = crate::update::check();
            #[cfg(windows)]
            post(Job::StartupVersionChecked(result));
            #[cfg(not(windows))]
            if let Ok(Some(version)) = result {
                post(Job::UpdateFound(version, false));
            }
        });
    }

    #[cfg(windows)]
    pub(super) fn startup_version_checked(&mut self, result: Result<Option<String>, String>) {
        self.update_check_started = false;
        let manual = std::mem::take(&mut self.manual_update_requested);
        if self.settings.auto_update {
            self.manual_update_requested = manual;
            self.schedule_startup_update();
            return;
        }
        match result {
            Ok(Some(version)) if manual || self.settings.check_updates => {
                self.post()(Job::UpdateFound(version, manual));
            }
            Ok(None) if manual => {
                self.toast(format!("已是最新版本 {}", crate::update::CURRENT_VERSION));
            }
            Err(error) if manual => self.toast(format!("检查更新失败：{error}")),
            _ => {}
        }
    }

    #[cfg(windows)]
    fn schedule_auto_update(&mut self) {
        if !self.settings.auto_update || self.update_check_started || self.staged_update.is_some() {
            return;
        }
        self.update_check_started = true;
        let post = self.post();
        std::thread::spawn(move || {
            post(Job::AutoUpdateFinished {
                result: crate::auto_update::check_and_stage(),
                manual: false,
            });
        });
    }

    #[cfg(windows)]
    pub(super) fn auto_update_finished(
        &mut self,
        result: Result<Option<crate::auto_update::StagedUpdate>, String>,
        manual: bool,
    ) {
        self.update_check_started = false;
        let manual = std::mem::take(&mut self.manual_update_requested) || manual;
        match result {
            Ok(Some(update)) if self.settings.auto_update => {
                self.toast(format!(
                    "检测到新版本 {}，已安装好，重启应用以更新",
                    update.version
                ));
                if let Some(previous) = self.staged_update.replace(update) {
                    crate::auto_update::discard(previous);
                }
            }
            Ok(Some(update)) => {
                let version = update.version.clone();
                crate::auto_update::discard(update);
                if manual || self.settings.check_updates {
                    self.post()(Job::UpdateFound(version, manual));
                }
            }
            Ok(None) if manual => {
                self.toast(format!("已是最新版本 {}", crate::update::CURRENT_VERSION))
            }
            Ok(None) => {}
            Err(error) if manual => self.toast(format!("检查更新失败：{error}")),
            Err(_) if self.settings.check_updates => self.schedule_version_notice(),
            Err(_) => {}
        }
    }

    #[cfg(windows)]
    fn schedule_version_notice(&self) {
        let post = self.post();
        std::thread::spawn(move || {
            if let Ok(Some(version)) = crate::update::check() {
                post(Job::UpdateFound(version, false));
            }
        });
    }

    pub(super) fn update_preference_changed(&mut self) {
        #[cfg(windows)]
        if !self.settings.auto_update {
            if let Some(update) = self.staged_update.take() {
                crate::auto_update::discard(update);
            }
            if !self.settings.check_updates {
                return;
            }
            if self.settings.check_updates {
                self.schedule_version_check();
            }
            return;
        }
        self.schedule_startup_update();
    }

    #[cfg(windows)]
    pub(crate) fn start_staged_update(&mut self) -> bool {
        if !self.settings.auto_update {
            if let Some(update) = self.staged_update.take() {
                crate::auto_update::discard(update);
            }
            return true;
        }
        let Some(update) = self.staged_update.take() else {
            return true;
        };
        match crate::auto_update::start_after_exit(&update) {
            Ok(()) => true,
            Err(error) => {
                crate::auto_update::discard(update);
                self.toast(format!("无法启动自动更新：{error}"));
                false
            }
        }
    }
}
