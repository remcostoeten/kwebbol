use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use qrcode::{Color, QrCode};

use async_channel::Sender;
use gpui_kit::prelude::FluentBuilder;

use gpui_kit::component::{FocusTrapElement, TitleBar, window_paddings};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::commands::Command;
use crate::model::{Filter, MessageId};
use crate::palette::px;
use crate::palette::*;
use crate::settings::{SIDEBAR_NARROWEST, SIDEBAR_RAIL, SIDEBAR_WIDEST, Settings, zoom_step};
use crate::store::{Link, Store, StoreEvent};
use crate::tray::{Action, Announcement, Snapshot, Tray};
use crate::ui::about::{About, AboutClosed};
use crate::ui::attach::{AttachChoice, CardClosed};
use crate::ui::call::CallBar;
use crate::ui::command_palette::{CommandPalette, PaletteEvent};
use crate::ui::contact::ContactSheet;
use crate::ui::conversation::{
    Conversation, ForwardMessage, MessageContact, OpenCard, OpenInfo, OpenMessageInfo,
};
use crate::ui::forward::{ForwardClosed, ForwardSheet};
use crate::ui::info::{InfoEvent, InfoPage};
use crate::ui::invite::{GroupJoined, InviteSheet};
use crate::ui::location::LocationSheet;
use crate::ui::message_info::MessageInfoSheet;
use crate::ui::parts::{text_button, window_button};
use crate::ui::phone_link::{PhoneLink, PhoneLinkClosed};
use crate::ui::poll::PollSheet;
use crate::ui::settings::{SettingsEvent, SettingsPage};
use crate::ui::sidebar::{Sidebar, SidebarEvent};
use crate::ui::status::{StatusClosed, StatusComposer};

actions!(
    kwebbol,
    [Quit, Hide, Search, OpenPalette, SaveSearch, Find, NextChat, PreviousChat, Attach, OpenEmoji, Voice, OpenSettings, ToggleMute, TogglePin, NewChat, ToggleArchive, OpenAbout, ZoomIn, ZoomOut, ZoomReset, ToggleSidebar]
);

const ZOOM_IN_KEYS: [&str; 3] = if cfg!(target_os = "macos") {
    ["cmd-+", "cmd-shift-=", "cmd-shift-+"]
} else {
    ["ctrl-+", "ctrl-shift-=", "ctrl-shift-+"]
};
const ZOOM_OUT_KEYS: [&str; 2] = if cfg!(target_os = "macos") { ["cmd-_", "cmd-shift-_"] } else { ["ctrl-_", "ctrl-shift-_"] };

actions!(kwebbol, [OpenChat1, OpenChat2, OpenChat3, OpenChat4, OpenChat5, OpenChat6, OpenChat7, OpenChat8, OpenChat9]);

const SIDEBAR_STEP: f32 = 24.;
const SAVE_AFTER: Duration = Duration::from_millis(400);

struct SidebarEdge;

impl Render for SidebarEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

enum Page {
    About(Entity<About>),
    Settings(Entity<SettingsPage>),
    Info(Entity<InfoPage>),
}

impl Page {
    fn view(&self) -> AnyView {
        match self {
            Self::About(page) => page.clone().into(),
            Self::Settings(page) => page.clone().into(),
            Self::Info(page) => page.clone().into(),
        }
    }
}

pub struct Messenger {
    store: Entity<Store>,
    sidebar: Entity<Sidebar>,
    conversation: Entity<Conversation>,
    call_bar: Entity<CallBar>,
    status: Option<(Entity<StatusComposer>, Subscription)>,
    forward: Option<(Entity<ForwardSheet>, Subscription)>,
    page: Option<(Page, Subscription)>,
    saving: Option<Task<()>>,
    qr: Option<(SharedString, Arc<Image>)>,
    phone_link: Option<(Entity<PhoneLink>, Subscription)>,
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    tray: Option<Tray>,
    tray_snapshot: Snapshot,
    actions: Sender<Action>,
    new_chat: Option<Entity<InputState>>,
    new_chat_query: String,
    new_chat_targets: Vec<(String, String)>,
    new_chat_contacts_revision: u64,
    _subscriptions: Vec<Subscription>,
    card: Option<(AnyView, Subscription)>,
    palette: Option<(Entity<CommandPalette>, Subscription)>,
    palette_open: bool,
    before_palette: Option<FocusHandle>,
}

/**
 * @name bind_shortcuts
 * @description Registers the app's keyboard shortcuts from the settings, skipping any that do not parse.
 *
 * @example
 * bind_shortcuts(&settings, cx);
 */
pub fn bind_shortcuts(settings: &Settings, cx: &mut App) {
    let actions: [(&str, Box<dyn gpui_kit::Action>); 20] = [
        ("quit", Box::new(Quit)),
        ("hide", Box::new(Hide)),
        ("palette", Box::new(OpenPalette)),
        ("save_search", Box::new(SaveSearch)),
        ("find", Box::new(Find)),
        ("next_chat", Box::new(NextChat)),
        ("previous_chat", Box::new(PreviousChat)),
        ("attach", Box::new(Attach)),
        ("emoji", Box::new(OpenEmoji)),
        ("voice", Box::new(Voice)),
        ("settings", Box::new(OpenSettings)),
        ("mute", Box::new(ToggleMute)),
        ("pin", Box::new(TogglePin)),
        ("new_chat", Box::new(NewChat)),
        ("archive", Box::new(ToggleArchive)),
        ("about", Box::new(OpenAbout)),
        ("zoom_in", Box::new(ZoomIn)),
        ("zoom_out", Box::new(ZoomOut)),
        ("zoom_reset", Box::new(ZoomReset)),
        ("sidebar", Box::new(ToggleSidebar)),
    ];
    let mut bindings = Vec::new();
    let defaults = Settings::default();
    if settings.shortcut("zoom_in") == defaults.shortcut("zoom_in") {
        bindings.extend(ZOOM_IN_KEYS.map(|keys| KeyBinding::new(keys, ZoomIn, None)));
    }
    if settings.shortcut("zoom_out") == defaults.shortcut("zoom_out") {
        bindings.extend(ZOOM_OUT_KEYS.map(|keys| KeyBinding::new(keys, ZoomOut, None)));
    }
    let outside_text = KeyBindingContextPredicate::parse("!Input").ok().map(Rc::new);
    let search = settings.shortcut("search");
    let types_text = !["ctrl-", "alt-", "cmd-", "super-"].iter().any(|held| search.contains(held));
    match KeyBinding::load(&search, Box::new(Search), outside_text.clone().filter(|_| types_text), false, None, cx) {
        Ok(binding) => bindings.push(binding),
        Err(_) => log::warn!("ignoring shortcut \"{search}\" for search: not a valid keystroke"),
    }
    for (name, action) in actions {
        let keys = settings.shortcut(name);
        match KeyBinding::load(&keys, action, None, false, None, cx) {
            Ok(binding) => bindings.push(binding),
            Err(_) => log::warn!("ignoring shortcut \"{keys}\" for {name}: not a valid keystroke"),
        }
    }
    let chats: [Box<dyn gpui_kit::Action>; 9] = [
        Box::new(OpenChat1),
        Box::new(OpenChat2),
        Box::new(OpenChat3),
        Box::new(OpenChat4),
        Box::new(OpenChat5),
        Box::new(OpenChat6),
        Box::new(OpenChat7),
        Box::new(OpenChat8),
        Box::new(OpenChat9),
    ];
    for (place, action) in chats.into_iter().enumerate() {
        let name = format!("chat_{}", place + 1);
        let keys = settings.shortcut(&name);
        match KeyBinding::load(&keys, action, outside_text.clone(), false, None, cx) {
            Ok(binding) => bindings.push(binding),
            Err(_) => log::warn!("ignoring shortcut \"{keys}\" for {name}: not a valid keystroke"),
        }
    }
    cx.bind_keys(bindings);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/**
 * @name fill_menu_bar
 * @description Adds the app menu that every Mac app has at the top of the screen.
 *
 * @example
 * fill_menu_bar(cx);
 */
#[cfg(target_os = "macos")]
pub fn fill_menu_bar(cx: &App) {
    cx.set_menus([Menu::new("Kwebbol").items([
        MenuItem::action("Changes and Features", OpenAbout),
        MenuItem::action("Settings…", OpenSettings),
        MenuItem::separator(),
        MenuItem::action("Quit Kwebbol", Quit),
    ])]);
}

/**
 * @name show_windows
 * @description Brings the window back when the Dock icon is clicked.
 *
 * @example
 * app.on_reopen(show_windows);
 */
#[cfg(target_os = "macos")]
pub fn show_windows(cx: &mut App) {
    for window in cx.windows() {
        window.update(cx, |_, window, _| window.activate_window()).ok();
    }
}

impl Messenger {
    pub fn new(settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.new(|cx| Store::new(settings, cx));
        let hidden = crate::autostart::launched_at_login();
        let active = !hidden && window.is_window_active();
        store.update(cx, |store, cx| store.set_window_active(active, cx));
        let sidebar = cx.new(|cx| Sidebar::new(store.clone(), window, cx));
        let conversation = cx.new(|cx| Conversation::new(store.clone(), window, cx));
        let call_bar = cx.new(|cx| CallBar::new(store.clone(), cx));
        let (actions, action_rx) = async_channel::unbounded();
        let contacts_revision = store.read(cx).contacts_revision();
        let tray_snapshot = store.read(cx).tray_snapshot();
        {
            let actions = actions.clone();
            let program = crate::running::Launch::current().program;
            crate::running::listen(&crate::running::socket_path(), program, move |token| {
                actions.try_send(Action::LaunchedAgain(token)).ok();
            });
        }
        let tray = (hidden || cfg!(not(target_os = "linux")))
            .then(|| crate::tray::start(tray_snapshot.clone(), actions.clone()))
            .flatten();
        #[cfg(target_os = "linux")]
        if !hidden {
            let (snapshot, actions) = (tray_snapshot.clone(), actions.clone());
            cx.spawn(async move |this, cx| {
                let tray = cx
                    .background_executor()
                    .spawn(async move { crate::tray::start(snapshot, actions) })
                    .await;
                this.update(cx, |this, _| {
                    if let Some(tray) = &tray {
                        tray.update(this.tray_snapshot.clone());
                    }
                    this.tray = tray;
                })
                .ok();
            })
            .detach();
        }
        let subscriptions = vec![
            cx.subscribe_in(&sidebar, window, Self::on_sidebar),
            cx.subscribe_in(&store, window, Self::on_store),
            cx.subscribe_in(&conversation, window, |this, _, event: &ForwardMessage, window, cx| {
                this.open_forward(event.0, window, cx);
            }),
            cx.subscribe_in(&conversation, window, |this, _, event: &OpenCard, window, cx| {
                this.open_card(event.0, window, cx);
            }),
            cx.subscribe_in(&conversation, window, |this, _, event: &MessageContact, window, cx| {
                this.start_chat(event.jid.clone(), event.name.clone(), window, cx);
            }),
            cx.subscribe_in(&conversation, window, |this, _, _: &OpenInfo, window, cx| {
                this.open_info(window, cx);
            }),
            cx.subscribe_in(&conversation, window, |this, _, event: &OpenMessageInfo, window, cx| {
                this.open_message_info(event.0, window, cx);
            }),
            cx.observe_window_bounds(window, |_, _, cx| cx.notify()),
            // A focused button can leave the screen, and keys stop arriving when nothing has the focus.
            cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                this.store.update(cx, |store, cx| store.set_window_active(active, cx));
                this.sync_tray(cx);
            }),
            cx.observe(&store, |this, store, cx| {
                let code = store.read(cx).qr().cloned();
                if this.qr.as_ref().map(|(c, _)| c) != code.as_ref() {
                    this.qr = code.and_then(|code| qr_image(&code).map(|image| (code, image)));
                }
                if store.read(cx).linked() {
                    this.phone_link = None;
                }
                if let Some((Page::Info(info), _)) = &this.page {
                    let chat = info.read(cx).chat().clone();
                    let store = store.read(cx);
                    if !store.linked() || store.chat(&chat).is_none() {
                        this.page = None;
                    }
                }
                let revision = store.read(cx).contacts_revision();
                if this.new_chat_contacts_revision != revision {
                    this.new_chat_contacts_revision = revision;
                    if this.new_chat.is_some() {
                        this.new_chat_targets = this.search_new_chat_targets(cx);
                    }
                }
                this.sync_tray(cx);
                cx.notify();
            }),
        ];
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(action) = action_rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.tray_action(action, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let keep_running = weak.upgrade().is_some_and(|this| this.read(cx).stays_in_tray(cx));
            if keep_running {
                window.minimize_window();
            }
            !keep_running
        });
        if hidden && tray.is_some() {
            window.minimize_window();
        }
        conversation.update(cx, |conversation, cx| conversation.focus_composer(window, cx));
        Self {
            store,
            sidebar,
            conversation,
            call_bar,
            status: None,
            forward: None,
            page: None,
            saving: None,
            qr: None,
            phone_link: None,
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            tray,
            tray_snapshot,
            actions,
            new_chat: None,
            new_chat_query: String::new(),
            new_chat_targets: Vec::new(),
            new_chat_contacts_revision: contacts_revision,
            _subscriptions: subscriptions,
            card: None,
            palette: None,
            palette_open: false,
            before_palette: None,
        }
    }

    fn stays_in_tray(&self, cx: &App) -> bool {
        self.tray.is_some() && self.store.read(cx).settings().close_to_tray
    }

    fn render_title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (glyph, label) = if window.is_maximized() {
            ("restore", "Restore")
        } else {
            ("maximize", "Maximize")
        };
        TitleBar::new()
            .window_controls(false)
            .h(px(34.))
            .pr(px(8.))
            .border_b_0()
            .bg(themed_rgb(CANVAS))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        window_button("minimize", "Minimize").on_click(|_, window, _| window.minimize_window()),
                    )
                    .child(window_button(glyph, label).on_click(|_, window, _| window.zoom_window()))
                    .child(window_button("close", "Close window").on_click(cx.listener(|this, _, window, cx| {
                        if this.stays_in_tray(cx) {
                            window.minimize_window();
                        } else {
                            window.remove_window();
                        }
                    }))),
            )
    }

    fn sync_tray(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.store.read(cx).tray_snapshot();
        if snapshot != self.tray_snapshot {
            self.tray_snapshot = snapshot.clone();
            if let Some(tray) = &self.tray {
                tray.update(snapshot);
            }
        }
    }

    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.minimize_window();
        self.store.update(cx, |store, cx| store.set_window_active(false, cx));
        self.sync_tray(cx);
    }

    fn tray_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Show => window.activate_window(),
            Action::Hide => self.hide_to_tray(window, cx),
            Action::ToggleWindow => {
                if window.is_window_active() {
                    self.hide_to_tray(window, cx);
                } else {
                    window.activate_window();
                }
            }
            Action::LaunchedAgain(token) => {
                #[cfg(target_os = "linux")]
                gpui_linux::set_activation_token(token);
                #[cfg(not(target_os = "linux"))]
                drop(token);
                window.activate_window();
            }
            Action::OpenChat(chat) => {
                window.activate_window();
                self.open_chat(chat.into(), window, cx);
            }
            Action::MarkRead(chat) => {
                self.store.update(cx, |store, cx| store.read_chat(&chat, cx));
            }
            Action::Reply { chat, text } => {
                self.store
                    .update(cx, |store, cx| store.reply_to_chat(&chat, text.into(), cx));
            }
            Action::NewChat => {
                window.activate_window();
                self.page = None;
                self.status = None;
                self.forward = None;
                self.card = None;
                self.palette_open = false;
                if self.store.read(cx).linked() {
                    self.open_new_chat(window, cx);
                } else {
                    cx.notify();
                }
            }
            Action::AnswerCall => {
                self.store.update(cx, |store, cx| store.answer_call(cx));
            }
            Action::EndCall => {
                self.store.update(cx, |store, cx| store.end_call(cx));
            }
            Action::ToggleCallMute => {
                self.store.update(cx, |store, cx| store.toggle_call_mute(cx));
            }
            Action::SecondaryActivate => {
                let in_call = self
                    .store
                    .read(cx)
                    .call()
                    .is_some_and(|call| !matches!(call.phase, crate::model::CallPhase::Ringing { .. }));
                if in_call {
                    self.store.update(cx, |store, cx| store.toggle_call_mute(cx));
                } else {
                    self.store.update(cx, |store, cx| store.toggle_notifications(cx));
                }
            }
            Action::EnableNotifications => {
                self.store.update(cx, |store, cx| store.enable_notifications(cx));
            }
            Action::SnoozeNotifications(choice) => {
                self.store.update(cx, |store, cx| store.snooze_notifications(choice, cx));
            }
            Action::ToggleNotificationPreviews => {
                self.store.update(cx, |store, cx| {
                    store.update_settings(|s| s.notification_previews = !s.notification_previews, cx)
                });
            }
            Action::Quit => cx.quit(),
        }
    }

    fn on_store(
        &mut self,
        store: &Entity<Store>,
        event: &StoreEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let StoreEvent::Invite(code) = event {
            self.open_invite(code.clone(), window, cx);
            return;
        }
        let now = chrono::Local::now().timestamp();
        let settings = store.read(cx).settings().clone();
        if !settings.notifications_enabled(now) {
            return;
        }
        if settings.notifications_muted_until.is_some() {
            store.update(cx, |store, cx| store.refresh_notification_snooze(cx));
        }
        let active = window.is_window_active();
        let notices = match event {
            StoreEvent::Incoming(notices) => notices,
            StoreEvent::Ringing(notice) => {
                let announcement = Announcement {
                    title: notice.title.clone(),
                    body: notice.body.clone(),
                    chat: notice.chat.to_string(),
                    ringing: true,
                    avatar: notice.avatar.clone(),
                };
                crate::tray::announce(announcement, self.actions.clone(), cx);
                return;
            }
            StoreEvent::Invite(_) => return,
        };
        let current = store.read(cx).current_id().cloned();
        for notice in notices {
            if active && current.as_ref() == Some(&notice.chat) {
                continue;
            }
            let body = if settings.notification_previews {
                notice.body.clone()
            } else {
                "New message".to_string()
            };
            let announcement = Announcement {
                title: notice.title.clone(),
                body,
                chat: notice.chat.to_string(),
                ringing: false,
                avatar: notice.avatar.clone(),
            };
            crate::tray::announce(announcement, self.actions.clone(), cx);
        }
    }

    fn on_sidebar(
        &mut self,
        _: &Entity<Sidebar>,
        event: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SidebarEvent::Open(id) => {
                self.open_chat(id.clone(), window, cx);
            }
            SidebarEvent::OpenMessage(id, wire_id) => {
                self.open_chat(id.clone(), window, cx);
                self.conversation
                    .update(cx, |conversation, cx| conversation.show_message(wire_id.clone(), cx));
            }
            SidebarEvent::StartChat(jid, name) => self.start_chat(jid.clone(), name.clone(), window, cx),
            SidebarEvent::KeepSearch => {
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.restore_focus(window, cx));
            }
            SidebarEvent::NewChat => self.open_new_chat(window, cx),
            SidebarEvent::NewStatus => self.open_status(window, cx),
            SidebarEvent::Settings => self.toggle_settings(window, cx),
            SidebarEvent::Search => self.focus_search(window, cx),
            SidebarEvent::Palette => self.open_palette(window, cx),
        }
    }

    fn remeasure(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.read(cx).remeasure();
        self.conversation.read(cx).remeasure();
        window.refresh();
    }

    fn set_zoom(&mut self, change: fn(u32) -> u32, window: &mut Window, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.update_settings(|settings| settings.zoom = change(settings.zoom), cx)
        });
        crate::palette::apply_theme(self.store.read(cx).settings().theme, cx);
        self.remeasure(window, cx);
    }

    fn change_sidebar(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.preview_settings(change, cx));
        self.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            this.update(cx, |this, cx| {
                this.store.update(cx, |store, cx| store.update_settings(|_| {}, cx));
            })
            .ok();
        }));
        cx.notify();
    }

    fn sidebar_width(&self, window: &Window, cx: &App) -> f32 {
        let frame = window_paddings(window);
        let width = window.viewport_size().width - frame.left - frame.right;
        self.store.read(cx).settings().sidebar_in(f32::from(width) / zoom())
    }

    fn on_edge_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.sidebar_width(window, cx);
        let target = match event.keystroke.key.as_str() {
            "left" if width <= SIDEBAR_NARROWEST => 0.,
            "left" => width - SIDEBAR_STEP,
            "right" if width <= SIDEBAR_RAIL => SIDEBAR_NARROWEST,
            "right" => width + SIDEBAR_STEP,
            _ => return,
        };
        cx.stop_propagation();
        self.change_sidebar(|settings| settings.drag_sidebar(target), cx);
    }

    fn render_edge(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("sidebar-edge")
            .group("sidebar-edge")
            .role(Role::Splitter)
            .aria_label("Width of the chat list")
            .aria_min_numeric_value(SIDEBAR_RAIL as f64)
            .aria_max_numeric_value(SIDEBAR_WIDEST as f64)
            .aria_numeric_value(width as f64)
            .focusable()
            .tab_index(0)
            .absolute()
            .top_0()
            .bottom(px(8.))
            .left(px(width - 5.))
            .w(px(9.))
            .flex()
            .justify_center()
            .occlude()
            .cursor_col_resize()
            .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
            .child(
                div()
                    .h_full()
                    .w(px(3.))
                    .rounded(px(2.))
                    .group_hover("sidebar-edge", |style| style.bg(themed_rgb(WAVE))),
            )
            .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| SidebarEdge))
            .on_key_down(cx.listener(Self::on_edge_key))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.change_sidebar(
                        |settings| {
                            settings.sidebar_width = None;
                            settings.sidebar_collapsed = false;
                        },
                        cx,
                    );
                }
            }))
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        if matches!(self.page, Some((Page::Settings(_), _))) {
            self.close_page(window, cx);
            return;
        }
        let page = cx.new(|cx| SettingsPage::new(self.store.clone(), window, cx));
        let events = cx.subscribe_in(&page, window, |this, _, event: &SettingsEvent, window, cx| match event {
            SettingsEvent::Closed => this.close_page(window, cx),
            SettingsEvent::About => this.toggle_about(window, cx),
            SettingsEvent::Changed => {
                let enter_sends = this.store.read(cx).settings().enter_sends;
                this.conversation
                    .update(cx, |conversation, cx| {
                        conversation.set_enter_sends(enter_sends, cx);
                        conversation.follow_link(cx);
                    });
                this.remeasure(window, cx);
            }
        });
        self.page = Some((Page::Settings(page), events));
        cx.notify();
    }

    fn toggle_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        if matches!(self.page, Some((Page::About(_), _))) {
            self.close_page(window, cx);
            return;
        }
        let page = cx.new(|cx| About::new(window, cx));
        let events = cx.subscribe_in(&page, window, |this, _, _: &AboutClosed, window, cx| {
            this.close_page(window, cx);
        });
        self.page = Some((Page::About(page), events));
        cx.notify();
    }

    fn open_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.store.read(cx).current_id().cloned() else {
            return;
        };
        self.palette_open = false;
        let page = cx.new(|cx| InfoPage::new(self.store.clone(), chat, window, cx));
        let events = cx.subscribe_in(&page, window, |this, _, event: &InfoEvent, window, cx| match event {
            InfoEvent::Closed => this.close_page(window, cx),
            InfoEvent::ShowMessage(wire_id) => {
                this.close_page(window, cx);
                this.conversation
                    .update(cx, |conversation, cx| conversation.show_message(wire_id.clone(), cx));
            }
            InfoEvent::OpenChat { jid, name } => this.start_chat(jid.clone(), name.clone(), window, cx),
        });
        self.page = Some((Page::Info(page), events));
        cx.notify();
    }

    fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        self.conversation.update(cx, |c, cx| c.focus_composer(window, cx));
        cx.notify();
    }

    fn open_phone_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PhoneLink::new(self.store.clone(), window, cx));
        let closed = cx.subscribe_in(&view, window, |this, _, _: &PhoneLinkClosed, window, cx| {
            this.close_phone_link(window, cx);
        });
        self.phone_link = Some((view, closed));
        cx.notify();
    }

    fn close_phone_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phone_link.take().is_some() {
            self.store.update(cx, |store, cx| store.cancel_link_code(cx));
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn open_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = cx.new(|cx| StatusComposer::new(self.store.clone(), window, cx));
        let closed = cx.subscribe_in(&composer, window, |this, _, _: &StatusClosed, window, cx| {
            this.close_status(window, cx);
        });
        self.status = Some((composer, closed));
        cx.notify();
    }

    fn close_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = None;
        self.conversation.update(cx, |c, cx| c.focus_composer(window, cx));
        cx.notify();
    }

    fn open_forward(&mut self, message: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = cx.new(|cx| ForwardSheet::new(self.store.clone(), message, window, cx));
        let closed = cx.subscribe_in(&sheet, window, |this, _, _: &ForwardClosed, window, cx| {
            this.close_forward(window, cx);
        });
        self.forward = Some((sheet, closed));
        cx.notify();
    }

    fn close_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.forward = None;
        self.conversation.update(cx, |c, cx| c.focus_composer(window, cx));
        cx.notify();
    }

    fn open_message_info(&mut self, message: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let sheet = cx.new(|cx| MessageInfoSheet::new(store, message, window, cx));
        let closed = cx.subscribe_in(&sheet, window, Self::on_card_closed);
        self.card = Some((sheet.into(), closed));
        cx.notify();
    }

    fn open_card(&mut self, choice: AttachChoice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.store.read(cx).current_id().cloned() else {
            return;
        };
        let store = self.store.clone();
        self.card = match choice {
            AttachChoice::File => None,
            AttachChoice::Poll => {
                let sheet = cx.new(|cx| PollSheet::new(store, chat, window, cx));
                let closed = cx.subscribe_in(&sheet, window, Self::on_card_closed);
                Some((sheet.into(), closed))
            }
            AttachChoice::Contact => {
                let sheet = cx.new(|cx| ContactSheet::new(store, chat, window, cx));
                let closed = cx.subscribe_in(&sheet, window, Self::on_card_closed);
                Some((sheet.into(), closed))
            }
            AttachChoice::Location => {
                let sheet = cx.new(|cx| LocationSheet::new(store, chat, window, cx));
                let closed = cx.subscribe_in(&sheet, window, Self::on_card_closed);
                Some((sheet.into(), closed))
            }
        };
        cx.notify();
    }

    fn open_invite(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        let store = self.store.clone();
        let sheet = cx.new(|cx| InviteSheet::new(store, code, window, cx));
        let closed = cx.subscribe_in(&sheet, window, Self::on_card_closed);
        let joined = cx.subscribe_in(&sheet, window, |this, _, event: &GroupJoined, window, cx| {
            this.close_card(window, cx);
            this.start_chat(event.jid.clone(), event.name.clone(), window, cx);
        });
        self.card = Some((sheet.into(), Subscription::join(closed, joined)));
        cx.notify();
    }

    fn on_card_closed<T: 'static>(&mut self, _: &Entity<T>, event: &CardClosed, window: &mut Window, cx: &mut Context<Self>) {
        if event.sent {
            self.conversation.update(cx, |c, cx| c.show_newest(cx));
        }
        self.close_card(window, cx);
    }

    fn close_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.card = None;
        self.conversation.update(cx, |c, cx| c.focus_composer(window, cx));
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet_open() || self.conversation.read(cx).lightbox_open() {
            return;
        }
        let mut text = None;
        if !self.palette_open {
            let sidebar = self.sidebar.read(cx);
            text = Some(sidebar.query(cx)).filter(|text| !text.trim().is_empty());
            let had_menu = self.conversation.update(cx, |c, cx| c.close_menu(cx));
            self.before_palette = window.focused(cx).filter(|_| !had_menu);
            self.palette_open = true;
        }
        let palette = match &self.palette {
            Some((palette, _)) => palette.clone(),
            None => {
                let palette = cx.new(|cx| CommandPalette::new(self.store.clone(), window, cx));
                let events = cx.subscribe_in(&palette, window, Self::on_palette);
                self.palette = Some((palette.clone(), events));
                palette
            }
        };
        palette.update(cx, |palette, cx| palette.show(text.as_deref(), window, cx));
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        match self.before_palette.take() {
            Some(focus) => window.focus(&focus, cx),
            None => self.conversation.update(cx, |c, cx| c.focus_composer(window, cx)),
        }
        cx.notify();
    }

    fn on_palette(
        &mut self,
        _: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_palette(window, cx);
        match event {
            PaletteEvent::Closed => {}
            PaletteEvent::Open(id) => self.open_chat(id.clone(), window, cx),
            PaletteEvent::OpenMessage(id, wire_id) => {
                self.open_chat(id.clone(), window, cx);
                self.conversation
                    .update(cx, |conversation, cx| conversation.show_message(wire_id.clone(), cx));
            }
            PaletteEvent::StartChat(jid, name) => self.start_chat(jid.clone(), name.clone(), window, cx),
            PaletteEvent::Run(command) => self.run_command(*command, window, cx),
        }
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        match command {
            Command::NewChat => self.open_new_chat(window, cx),
            Command::Search => self.focus_search(window, cx),
            Command::Find => {
                self.page = None;
                self.conversation.update(cx, |c, cx| c.open_find(window, cx));
            }
            Command::SendFile => {
                self.page = None;
                self.conversation.update(cx, |c, cx| c.pick_file(window, cx));
            }
            Command::SendPoll => self.open_card(AttachChoice::Poll, window, cx),
            Command::SendContact => self.open_card(AttachChoice::Contact, window, cx),
            Command::SendLocation => self.open_card(AttachChoice::Location, window, cx),
            Command::Emoji => {
                self.page = None;
                self.conversation.update(cx, |c, cx| c.toggle_emoji(window, cx));
            }
            Command::Voice => {
                self.page = None;
                self.conversation.update(cx, |c, cx| c.start_recording(window, cx));
            }
            Command::Mute => self.store.update(cx, |store, cx| store.toggle_mute(cx)),
            Command::Pin => self.store.update(cx, |store, cx| store.toggle_pin(cx)),
            Command::Archive => self.store.update(cx, |store, cx| store.toggle_archive(cx)),
            Command::MarkUnread => self.store.update(cx, |store, cx| store.mark_unread(cx)),
            Command::NewStatus => self.open_status(window, cx),
            Command::Settings if matches!(self.page, Some((Page::Settings(_), _))) => {}
            Command::Settings => self.toggle_settings(window, cx),
            Command::Theme => {
                self.store.update(cx, |store, cx| {
                    store.update_settings(
                        |settings| {
                            settings.theme = match settings.theme {
                                ColorTheme::Sand => ColorTheme::Midnight,
                                ColorTheme::Midnight => ColorTheme::Sand,
                            }
                        },
                        cx,
                    )
                });
                apply_theme(self.store.read(cx).settings().theme, cx);
                self.remeasure(window, cx);
            }
            Command::Sidebar => {
                self.change_sidebar(|settings| settings.sidebar_collapsed = !settings.sidebar_collapsed, cx)
            }
            Command::ZoomIn => self.set_zoom(|zoom| zoom_step(zoom, true), window, cx),
            Command::ZoomOut => self.set_zoom(|zoom| zoom_step(zoom, false), window, cx),
            Command::ZoomReset => self.set_zoom(|_| 100, window, cx),
            Command::About if matches!(self.page, Some((Page::About(_), _))) => {}
            Command::About => self.toggle_about(window, cx),
            Command::Hide => window.minimize_window(),
            Command::Quit => cx.quit(),
        }
        cx.notify();
    }

    fn sheet_open(&self) -> bool {
        self.new_chat.is_some() || self.status.is_some() || self.forward.is_some() || self.card.is_some()
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet_open() || self.conversation.read(cx).lightbox_open() {
            return;
        }
        self.palette_open = false;
        if self.store.read(cx).settings().sidebar_collapsed {
            self.change_sidebar(|settings| settings.sidebar_collapsed = false, cx);
        }
        self.conversation.update(cx, |c, cx| {
            c.close_menu(cx);
        });
        self.sidebar.update(cx, |s, cx| s.focus_search(window, cx));
    }

    fn step_chat(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let order = store.visible(Filter::All, "");
        if order.is_empty() {
            return;
        }
        let at = store
            .current_id()
            .and_then(|current| order.iter().position(|id| id == current));
        let next = match at {
            Some(at) => (at as isize + step).clamp(0, order.len() as isize - 1) as usize,
            None => 0,
        };
        self.open_chat(order[next].clone(), window, cx);
    }

    fn open_chat_at(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.page.is_some()
            || self.palette_open
            || self.sheet_open()
            || self.conversation.read(cx).lightbox_open()
            || self.conversation.read(cx).emoji_open();
        if busy {
            return;
        }
        if let Some(id) = self.sidebar.read(cx).chat_at(place) {
            self.open_chat(id, window, cx);
        }
    }

    fn open_chat(&mut self, id: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.page = None;
        self.card = None;
        self.palette_open = false;
        self.conversation
            .update(cx, |conversation, cx| conversation.open(id, window, cx));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).linked() {
            if event.keystroke.key == "escape" {
                if self.page.is_some() {
                    self.close_page(window, cx);
                } else {
                    self.close_phone_link(window, cx);
                }
            }
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();

        if self.conversation.read(cx).lightbox_open() {
            let handled = match key {
                "escape" => {
                    self.conversation.update(cx, |c, cx| c.close_lightbox(window, cx));
                    true
                }
                "left" | "right" if self.conversation.read(cx).seeking_video(window, cx) => false,
                "left" => {
                    self.conversation.update(cx, |c, cx| c.step_lightbox(-1, window, cx));
                    true
                }
                "right" => {
                    self.conversation.update(cx, |c, cx| c.step_lightbox(1, window, cx));
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }

        if key == "enter"
            && modifiers.secondary(cx)
            && !self.store.read(cx).settings().enter_sends
            && self.conversation.read(cx).composer_focused(window, cx)
        {
            self.conversation.update(cx, |c, cx| c.send(window, cx));
            cx.stop_propagation();
            return;
        }

        if self.palette_open
            && !modifiers.modified()
            && matches!(key, "up" | "down")
            && let Some((palette, _)) = &self.palette
        {
            palette.update(cx, |palette, cx| palette.move_cursor(key == "down", cx));
            cx.stop_propagation();
            return;
        }

        let in_search = self.sidebar.read(cx).search_focused(window, cx);
        let in_list = self.sidebar.read(cx).list_focused(window);

        if (in_search || in_list) && !modifiers.modified() && (key == "up" || key == "down") {
            let step = if key == "down" { 1 } else { -1 };
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.move_cursor(step, window, cx));
            cx.stop_propagation();
            return;
        }

        if in_list && key == "enter" {
            let keep = modifiers.secondary(cx);
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.open_cursor_or_first(keep, cx));
            cx.stop_propagation();
            return;
        }

        if key != "escape" {
            return;
        }
        cx.stop_propagation();
        if self.palette_open {
            self.close_palette(window, cx);
            return;
        }
        if self.status.is_some() {
            self.close_status(window, cx);
            return;
        }
        if self.forward.is_some() {
            self.close_forward(window, cx);
            return;
        }
        if self.card.is_some() {
            self.close_card(window, cx);
            return;
        }
        if self.new_chat.take().is_some() {
            self.conversation.update(cx, |c, cx| c.focus_composer(window, cx));
            cx.notify();
            return;
        }
        if self.page.is_some() {
            self.close_page(window, cx);
            return;
        }
        if self.conversation.update(cx, |c, cx| c.cancel_delete(cx))
            || self.conversation.update(cx, |c, cx| c.close_pin_menu(window, cx))
            || self.conversation.update(cx, |c, cx| c.leave_chat_menu(window, cx))
            || self.conversation.update(cx, |c, cx| c.close_attach(window, cx))
        {
            return;
        }
        if self.conversation.update(cx, |c, cx| {
            let closed = c.close_menu(cx);
            if closed {
                c.focus_composer(window, cx);
            }
            closed
        }) {
            return;
        }
        if self.conversation.update(cx, |c, cx| c.cancel_compose(window, cx)) {
            return;
        }
        if self.conversation.update(cx, |c, cx| c.cancel_save_contact(window, cx)) {
            return;
        }
        if self.conversation.update(cx, |c, cx| c.pause_recording(cx)) {
            return;
        }
        if self.conversation.read(cx).is_find_open() && !in_search {
            self.conversation.update(cx, |c, cx| {
                c.close_find(window, cx);
                c.focus_composer(window, cx);
            });
            return;
        }
        if self.sidebar.read(cx).has_query(cx) {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.clear_search(window, cx));
            return;
        }
        if !in_search && !in_list && self.conversation.update(cx, |c, cx| c.remove_link_preview(cx)) {
            return;
        }
        if in_search || in_list {
            self.conversation
                .update(cx, |c, cx| c.focus_composer(window, cx));
        } else if self.conversation.read(cx).composer_focused(window, cx) {
            self.sidebar.update(cx, |sidebar, cx| sidebar.focus_list(window, cx));
        }
    }

    fn open_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name or phone number with country code"));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.new_chat_query = input.read(cx).value().to_string();
                    let targets = this.search_new_chat_targets(cx);
                    this.new_chat_targets = targets;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some((jid, name)) = this.new_chat_targets.first().cloned() {
                        this.start_chat(jid, name, window, cx);
                    }
                }
                _ => {}
            }
        });
        self._subscriptions.push(subscription);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.new_chat_query.clear();
        self.new_chat_targets = self.search_new_chat_targets(cx);
        self.new_chat_contacts_revision = self.store.read(cx).contacts_revision();
        self.new_chat = Some(input);
        cx.notify();
    }

    fn search_new_chat_targets(&self, cx: &App) -> Vec<(String, String)> {
        let query = self.new_chat_query.trim();
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let looks_like_number = digits.len() >= 8
            && query.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')'));
        let mut targets = Vec::new();
        if looks_like_number {
            let digits = digits.trim_start_matches("00").to_string();
            targets.push((format!("{digits}@s.whatsapp.net"), String::new()));
        }
        targets.extend(self.store.read(cx).contacts(query));
        targets
    }

    fn start_chat(&mut self, jid: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.store.update(cx, |store, cx| store.start_chat(jid, name, cx));
        self.new_chat = None;
        self.open_chat(id, window, cx);
    }

    fn render_new_chat(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let targets = self.new_chat_targets.clone();
        let input = self.new_chat.clone();
        deferred(
            div()
                .id("new-chat-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000b0))
                .flex()
                .justify_center()
                .pt(px(120.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.new_chat = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("new-chat")
                        .role(Role::Dialog)
                        .aria_label("New chat")
                        .tab_group()
                        .w(px(480.))
                        .max_h(px(520.))
                        .p(px(16.))
                        .rounded(px(14.))
                        .bg(themed_rgb(SHEET))
                        .border_1()
                        .border_color(themed_rgb(MENU_LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(div().text_size(text_px(18.)).font_weight(FontWeight(650.)).px(px(4.)).child("New chat"))
                        .child(
                            div()
                                .h(px(38.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .bg(themed_rgb(FIELD))
                                .flex()
                                .items_center()
                                .when_some(input, |el, input| {
                                    el.child(div().flex_1().child(Input::new(&input).appearance(false)))
                                }),
                        )
                        .child(
                            div()
                                .id("new-chat-results")
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .when(targets.is_empty(), |el| {
                                    el.child(
                                        div().py(px(12.)).child(
                                            gpui_empty_states::EmptyState::new("new-chat-empty", "No matching contacts")
                                                .description("Type a name from your contacts, or a number with its country code, like +31 6 12345678.")
                                                .illustration(gpui_empty_states::Illustration::Search)
                                                .colors(crate::ui::parts::empty_colors(SHEET))
                                                .animated(true),
                                        ),
                                    )
                                })
                                .children(targets.into_iter().enumerate().map(|(ix, (jid, name))| {
                                    let number = crate::model::phone_label(&jid);
                                    let title = if name.is_empty() { format!("Message {number}") } else { name.clone() };
                                    let (target_jid, target_name) = (jid.clone(), name.clone());
                                    div()
                                        .id(("new-chat-target", ix))
                                        .role(Role::Button)
                                        .aria_label(title.clone())
                                        .aria_description(number.clone())
                                        .focusable()
                                        .tab_index(0)
                                        .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .px(px(10.))
                                        .py(px(8.))
                                        .rounded(px(8.))
                                        .cursor_pointer()
                                        .when(ix == 0, |el| el.bg(themed_rgb(ACTIVE)))
                                        .hover(|s| s.bg(themed_rgb(HOVER)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_chat(target_jid.clone(), target_name.clone(), window, cx)
                                        }))
                                        .child(crate::ui::parts::avatar(
                                            crate::model::initials(if name.is_empty() { &number } else { &name }),
                                            crate::model::tint_for(&jid),
                                            32.,
                                        ))
                                        .child(
                                            div()
                                                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                                                .child(div().text_size(text_px(12.)).text_color(themed_rgb(tertiary())).child(number)),
                                        )
                                })),
                        )
                        .focus_trap("new-chat-trap", &self.dialog_focus),
                ),
        )
        .with_priority(3)
    }

    fn render_closed(&self, reason: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("messages-closed")
                    .role(Role::Alert)
                    .aria_label(format!("Your messages could not be opened: {reason}"))
                    .w(px(460.))
                    .p(px(32.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(text_px(22.))
                            .line_height(text_px(28.))
                            .font_weight(FontWeight(650.))
                            .child("Your messages could not be opened"),
                    )
                    .child(div().text_color(themed_rgb(SECONDARY)).child(reason))
                    .child(
                        div()
                            .text_color(themed_rgb(tertiary()))
                            .child("Nothing was changed or removed. Fix the cause, then try again."),
                    )
                    .child(
                        text_button("reopen", "Try again", true).on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.open_database(cx));
                        })),
                    ),
            )
    }

    fn render_pairing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let failed = store.stopped().is_some();
        let connecting = store.link() == Link::Connecting && self.qr.is_none();
        let step = |number: &'static str, text: &'static str| {
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(22.))
                        .flex_none()
                        .rounded_full()
                        .bg(themed_rgb(NEST))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(text_px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number),
                )
                .child(div().text_color(themed_rgb(SECONDARY)).line_height(text_px(22.)).child(text))
        };
        let scan_step = if self.phone_link.is_some() {
            "Tap Link a device, then Link with phone number instead."
        } else {
            "Tap Link a device and scan this code."
        };
        let qr: AnyElement = match &self.qr {
            Some((_, image)) => div()
                .size(px(280.))
                .rounded(px(12.))
                .bg(themed_rgb(STRONG))
                .p(px(14.))
                .child(img(image.clone()).size_full())
                .into_any_element(),
            None => div()
                .size(px(280.))
                .rounded(px(12.))
                .bg(themed_rgb(BAND))
                .flex()
                .items_center()
                .justify_center()
                .text_color(themed_rgb(tertiary()))
                .child(match (failed, connecting) {
                    (true, _) => "Not connected",
                    (false, true) => "Connecting to WhatsApp…",
                    (false, false) => "Preparing a code…",
                })
                .into_any_element(),
        };
        let code: AnyElement = match &self.phone_link {
            Some((view, _)) => view.clone().into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(qr)
                .when(!failed, |el| {
                    el.child(
                        text_button("link-with-number", "Link with phone number", false)
                            .on_click(cx.listener(|this, _, window, cx| this.open_phone_link(window, cx))),
                    )
                })
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(56.))
                    .p(px(40.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .child(
                        div()
                            .w(px(340.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(
                                div()
                                    .text_size(text_px(26.))
                                    .line_height(text_px(30.))
                                    .font_weight(FontWeight(650.))
                                    .child("Link your WhatsApp"),
                            )
                            .child(
                                div()
                                    .text_color(themed_rgb(tertiary()))
                                    .mb(px(6.))
                                    .child("Kwebbol links as a companion device, like WhatsApp Web. Your phone stays the main device."),
                            )
                            .child(step("1", "Open WhatsApp on your phone."))
                            .child(step("2", "Go to Settings, then Linked devices."))
                            .child(step("3", scan_step)),
                    )
                    .child(code),
            )
    }
}

impl Render for Messenger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let linked = self.store.read(cx).linked();
        let error = self.store.read(cx).error().cloned();
        let stopped = self.store.read(cx).stopped().cloned();
        let side = self.sidebar_width(window, cx);
        let root = div()
            .key_context("Messenger")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(themed_rgb(CANVAS))
            .text_color(themed_rgb(PRIMARY))
            .font_family(UI_FONT)
            .text_size(text_px(13.5))
            .line_height(text_px(19.5))
            .capture_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|_, _: &Hide, window, _| window.minimize_window()))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.toggle_settings(window, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.set_zoom(|zoom| zoom_step(zoom, true), window, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| this.set_zoom(|zoom| zoom_step(zoom, false), window, cx)))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| this.set_zoom(|_| 100, window, cx)))
            .on_action(cx.listener(|this, _: &OpenAbout, window, cx| this.toggle_about(window, cx)))
            .when(cfg!(target_os = "linux"), |el| el.child(self.render_title_bar(window, cx)))
            .when_some(error, |el, message| {
                let dismiss = banner_button("dismiss-app-error", "Dismiss error", "Dismiss").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.clear_error(cx));
                    },
                ));
                el.child(banner("app-error", message, dismiss))
            })
            .when_some(stopped, |el, reason| {
                let retry = banner_button("retry-connection", "Try to connect to WhatsApp again", "Try again")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.retry_connection(cx));
                    }));
                el.child(banner("connection-stopped", reason, retry))
            });
        if let Some(reason) = self.store.read(cx).closed().cloned() {
            return root.child(self.render_closed(reason, cx));
        }
        if self.store.read(cx).opening() {
            return root;
        }
        let page = self.page.as_ref().map(|(page, _)| page.view());
        if !linked {
            return match page {
                Some(page) => root.child(div().flex_1().min_h(px(0.)).pl(px(8.)).child(page)),
                None => root.child(self.render_pairing(cx)),
            };
        }
        root.on_action(cx.listener(|this, _: &Search, window, cx| this.focus_search(window, cx)))
        .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
        .on_action(cx.listener(|this, _: &SaveSearch, window, cx| {
            if let Some((palette, _)) = this.palette.as_ref().filter(|_| this.palette_open) {
                palette.update(cx, |palette, cx| palette.save_search(window, cx));
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
            this.change_sidebar(|settings| settings.sidebar_collapsed = !settings.sidebar_collapsed, cx);
        }))
        .on_action(cx.listener(|this, _: &Find, window, cx| {
            this.run_command(Command::Find, window, cx);
        }))
        .on_action(cx.listener(|this, _: &NextChat, window, cx| this.step_chat(1, window, cx)))
        .on_action(cx.listener(|this, _: &PreviousChat, window, cx| this.step_chat(-1, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat1, window, cx| this.open_chat_at(0, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat2, window, cx| this.open_chat_at(1, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat3, window, cx| this.open_chat_at(2, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat4, window, cx| this.open_chat_at(3, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat5, window, cx| this.open_chat_at(4, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat6, window, cx| this.open_chat_at(5, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat7, window, cx| this.open_chat_at(6, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat8, window, cx| this.open_chat_at(7, window, cx)))
        .on_action(cx.listener(|this, _: &OpenChat9, window, cx| this.open_chat_at(8, window, cx)))
        .on_action(cx.listener(|this, _: &Attach, window, cx| {
            this.run_command(Command::SendFile, window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenEmoji, window, cx| {
            this.run_command(Command::Emoji, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Voice, window, cx| {
            this.run_command(Command::Voice, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleMute, _, cx| {
            this.store.update(cx, |store, cx| store.toggle_mute(cx));
        }))
        .on_action(cx.listener(|this, _: &TogglePin, _, cx| {
            this.store.update(cx, |store, cx| store.toggle_pin(cx));
        }))
        .on_action(cx.listener(|this, _: &ToggleArchive, _, cx| {
            this.store.update(cx, |store, cx| store.toggle_archive(cx));
        }))
        .on_action(cx.listener(|this, _: &NewChat, window, cx| this.open_new_chat(window, cx)))
        .when(self.new_chat.is_some(), |el| el.child(self.render_new_chat(cx)))
        .when_some(self.status.as_ref().map(|(composer, _)| composer.clone()), |el, composer| {
            el.child(deferred(composer).with_priority(3))
        })
        .when_some(self.forward.as_ref().map(|(sheet, _)| sheet.clone()), |el, sheet| {
            el.child(deferred(sheet).with_priority(3))
        })
        .when_some(self.card.as_ref().map(|(sheet, _)| sheet.clone()), |el, sheet| {
            el.child(deferred(sheet).with_priority(3))
        })
        .when_some(
            self.palette.as_ref().filter(|_| self.palette_open).map(|(palette, _)| palette.clone()),
            |el, palette| el.child(deferred(palette).with_priority(3)),
        )
        .child(self.call_bar.clone())
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .relative()
                .on_drag_move(cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, _, cx| {
                    let width = f32::from(event.event.position.x - event.bounds.left()) / zoom();
                    this.change_sidebar(|settings| settings.drag_sidebar(width), cx);
                }))
                .child(
                    AnyView::from(self.sidebar.clone())
                        .cached(StyleRefinement::default().h_full().w(px(side)).flex_none()),
                )
                .child(match page {
                    Some(page) => page
                        .cached(StyleRefinement::default().h_full().flex_1().min_w(px(0.)))
                        .into_any_element(),
                    None => div()
                        .flex()
                        .h_full()
                        .flex_1()
                        .min_w(px(0.))
                        .child(self.conversation.clone())
                        .into_any_element(),
                })
                .child(self.render_edge(side, cx)),
        )
    }
}

fn banner(id: &'static str, message: SharedString, action: Stateful<Div>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(message.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(16.))
        .py(px(10.))
        .bg(themed_rgb(ACCENT))
        .text_color(themed_rgb(ON_ACCENT))
        .child(div().min_w(px(0.)).child(message))
        .child(action)
}

fn banner_button(id: &'static str, name: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .focusable()
        .tab_index(0)
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
        .focus_visible(|style| style.bg(themed_rgb(FOCUS)).text_color(themed_rgb(STRONG)))
        .child(label)
}

fn qr_image(code: &str) -> Option<Arc<Image>> {
    let qr = QrCode::new(code.as_bytes()).ok()?;
    let width = qr.width();
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {width}" shape-rendering="crispEdges"><rect width="{width}" height="{width}" fill="#fff"/>"##
    );
    for (ix, color) in qr.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            svg.push_str(&format!(
                r##"<rect x="{}" y="{}" width="1" height="1" fill="#000"/>"##,
                ix % width,
                ix / width
            ));
        }
    }
    svg.push_str("</svg>");
    Some(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
}
