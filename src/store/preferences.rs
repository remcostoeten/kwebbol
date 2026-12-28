use super::*;

impl Store {
    /**
     * @name preview_settings
     * @description Changes settings on screen without writing the file, for changes that follow the pointer.
     *
     * @example
     * store.preview_settings(|settings| settings.drag_sidebar(400.), cx);
     */
    pub fn preview_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.changed(cx);
    }

    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let started_minimized = self.settings.start_minimized;
        let hid_online = self.settings.hide_online;
        change(&mut self.settings);
        settings::apply(&self.settings);
        crate::plus::follow(&self.settings);
        if self.settings.hide_online != hid_online {
            self.bridge.send(Command::Presence {
                hidden: self.settings.hide_online,
            });
        }
        let settings = self.settings.clone();
        self.write("Could not save settings", cx, move || {
            settings::save_to(&settings::settings_path(), &settings).map_err(|error| error.to_string())
        });
        if self.settings.start_minimized != started_minimized
            && let Err(error) = crate::autostart::sync(self.settings.start_minimized)
        {
            self.error = Some(format!("Could not change what starts at login: {error}").into());
        }
        self.schedule_notification_snooze(cx);
        self.changed(cx);
    }

    /**
     * @name snooze_notifications
     * @description Mutes notifications until the chosen time, or turns them off permanently.
     *
     * @example
     * store.snooze_notifications(NotificationSnooze::Hour1, cx);
     */
    pub fn snooze_notifications(&mut self, choice: NotificationSnooze, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        self.update_settings(
            |settings| match choice {
                NotificationSnooze::Off => {
                    settings.notifications = false;
                    settings.notifications_muted_until = None;
                }
                timed => {
                    settings.notifications = true;
                    settings.notifications_muted_until = timed.ends(now);
                }
            },
            cx,
        );
    }

    /**
     * @name enable_notifications
     * @description Turns notifications back on and clears any active timed mute.
     *
     * @example
     * store.enable_notifications(cx);
     */
    pub fn enable_notifications(&mut self, cx: &mut Context<Self>) {
        self.update_settings(
            |settings| {
                settings.notifications = true;
                settings.notifications_muted_until = None;
            },
            cx,
        );
    }

    /**
     * @name toggle_notifications
     * @description Turns notifications off when active, or back on when muted or off.
     *
     * @example
     * store.toggle_notifications(cx);
     */
    pub fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        self.update_settings(|settings| settings.toggle_notifications(now), cx);
    }

    pub(super) fn schedule_notification_snooze(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        let Some(until) = self.settings.snooze_until(now) else {
            self.snooze_wake = None;
            return;
        };
        let wait = Duration::from_secs((until - now).max(1) as u64);
        self.snooze_wake = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |store, cx| store.refresh_notification_snooze(cx)).ok();
        }));
    }

    pub(crate) fn refresh_notification_snooze(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        if self.settings.clear_expired_snooze(now) {
            self.snooze_wake = None;
            let settings = self.settings.clone();
            self.write("Could not save settings", cx, move || {
                settings::save_to(&settings::settings_path(), &settings).map_err(|error| error.to_string())
            });
            self.changed(cx);
        }
    }
}
