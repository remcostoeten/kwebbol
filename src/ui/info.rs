mod contact;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{Chat, ChatId, GroupDetails, GroupMember, initials, phone_label};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::page::{page, scroll_with_arrows};
use crate::ui::parts::{avatar, icon_button, text_button};
use crate::ui::sidebar::chat_picture;

const INFO_WIDTH: f32 = 560.;
const FIRST_MEMBERS: usize = 50;
const MORE_MEMBERS: usize = 100;

pub enum InfoEvent {
    Closed,
    ShowMessage(String),
    OpenChat { jid: String, name: String },
}

pub struct InfoPage {
    store: Entity<Store>,
    chat: ChatId,
    shown_members: usize,
    confirm_leave: bool,
    copied: bool,
    shared: contact::SharedLists,
    reporting: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<InfoEvent> for InfoPage {}

impl InfoPage {
    pub fn new(
        store: Entity<Store>,
        chat: ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let group = store.read(cx).chat(&chat).is_some_and(|chat| chat.group);
        store.update(cx, |store, cx| {
            if group {
                store.load_group_info(&chat, cx);
            } else {
                store.load_contact_info(&chat, cx);
            }
        });
        let page = Self {
            store,
            chat,
            shown_members: FIRST_MEMBERS,
            confirm_leave: false,
            copied: false,
            shared: contact::SharedLists::default(),
            reporting: false,
            scroll: ScrollHandle::new(),
            focus,
            _subscription: subscription,
        };
        if !group {
            page.load_shared(cx);
        }
        page
    }

    pub fn chat(&self) -> &ChatId {
        &self.chat
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if scroll_with_arrows(&self.scroll, event) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn render_head(&self, chat: &Chat, window: &Window, cx: &mut Context<Self>) -> Div {
        let number =
            (!chat.group && chat.id.ends_with("@s.whatsapp.net")).then(|| phone_label(&chat.id));
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(chat_picture(chat, 96., window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .id("info-name")
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label(chat.name.clone())
                            .truncate()
                            .text_size(text_px(22.))
                            .line_height(text_px(28.))
                            .font_weight(FontWeight(650.))
                            .child(chat.name.clone()),
                    )
                    .children(
                        number.map(|number| div().text_color(themed_rgb(SECONDARY)).child(number)),
                    ),
            )
    }

    fn render_group(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(info) = self.store.read(cx).group_info(&self.chat) else {
            return Vec::new();
        };
        let (left, failed, details) = (info.left, info.failed, info.details.clone());
        let Some(details) = details else {
            return vec![self.render_missing(left, failed, cx)];
        };
        let mut sections = Vec::new();
        if left {
            sections.push(quiet("You left this group.").into_any_element());
        }
        sections.push(
            section("info-description", "Description".into())
                .child(if details.description.is_empty() {
                    quiet("No description.")
                } else {
                    div().child(details.description.clone())
                })
                .into_any_element(),
        );
        if let Some(link) = details.invite_link.clone().filter(|_| !left) {
            sections.push(self.render_invite(link, cx));
        }
        sections.push(self.render_members(&details, cx));
        if details.includes_me() && !left {
            sections.push(self.render_leave(cx));
        }
        sections
    }

    fn render_missing(&self, left: bool, failed: bool, cx: &mut Context<Self>) -> AnyElement {
        if left {
            return quiet("You left this group.").into_any_element();
        }
        if !failed {
            return quiet("Loading the group…").into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.))
            .child(quiet(
                "Could not load the group. Check your connection and try again.",
            ))
            .child(
                text_button("info-retry", "Try again", false).on_click(cx.listener(
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.store
                            .update(cx, |store, cx| store.load_group_info(&this.chat, cx));
                    },
                )),
            )
            .into_any_element()
    }

    fn render_invite(&self, link: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let copy = link.clone();
        section("info-invite", "Invite link".into())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(link))
                    .child(
                        text_button(
                            "info-copy-link",
                            if self.copied { "Copied" } else { "Copy link" },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                            this.copied = true;
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_members(&self, details: &GroupDetails, cx: &mut Context<Self>) -> AnyElement {
        let count = details.members.len();
        let title = if count == 1 {
            "1 member".to_string()
        } else {
            format!("{count} members")
        };
        section("info-members", title.into())
            .child(
                div()
                    .id("info-member-list")
                    .role(Role::List)
                    .aria_label("Members")
                    .children(
                        details
                            .members
                            .iter()
                            .take(self.shown_members)
                            .enumerate()
                            .map(|(ix, member)| member_row(ix, member)),
                    ),
            )
            .when(count > self.shown_members, |el| {
                el.child(div().flex().child(
                    text_button("info-more-members", "Show more members", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.shown_members += MORE_MEMBERS;
                            cx.notify();
                        }),
                    ),
                ))
            })
            .into_any_element()
    }

    fn render_leave(&self, cx: &mut Context<Self>) -> AnyElement {
        let confirm = self.confirm_leave;
        let label = if confirm {
            "Click again to leave"
        } else {
            "Leave group"
        };
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().flex_1().min_w(px(0.)).child(quiet(
                "You stop getting messages from this group. The chat stays here.",
            )))
            .child(
                text_button("info-leave", label, confirm).on_click(cx.listener(
                    |this, _, window, cx| {
                        if this.confirm_leave {
                            this.confirm_leave = false;
                            window.focus(&this.focus, cx);
                            this.store
                                .update(cx, |store, cx| store.leave_group(&this.chat, cx));
                        } else {
                            this.confirm_leave = true;
                        }
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }
}

impl Render for InfoPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = self
            .store
            .read(cx)
            .chat(&self.chat)
            .map(Chat::without_messages);
        let close = icon_button("info-close", "close", 18., false)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(InfoEvent::Closed)));
        let group = chat.as_ref().is_some_and(|chat| chat.group);
        let content = div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .w_full()
            .max_w(px(INFO_WIDTH))
            .when_some(chat, |el, chat| {
                let sections = if chat.group {
                    self.render_group(cx)
                } else {
                    self.render_contact(&chat, window, cx)
                };
                el.child(self.render_head(&chat, window, cx))
                    .children(sections)
            });
        let title = if group { "Group info" } else { "Contact info" };
        page(title, None, close, &self.scroll, content)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
    }
}

fn section(id: &'static str, title: SharedString) -> Div {
    div().flex().flex_col().gap(px(8.)).child(
        div()
            .id(id)
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(title.clone())
            .text_size(text_px(16.))
            .font_weight(FontWeight(650.))
            .child(title),
    )
}

fn quiet(text: &'static str) -> Div {
    div().text_color(themed_rgb(tertiary())).child(text)
}

fn member_row(ix: usize, member: &GroupMember) -> Stateful<Div> {
    let label = if member.admin {
        format!("{}, admin", member.name)
    } else {
        member.name.to_string()
    };
    div()
        .id(("info-member", ix))
        .role(Role::ListItem)
        .aria_label(label)
        .aria_description(member.number.clone())
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(5.))
        .child(avatar(initials(&member.name), member.tint, 32.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(member.name.clone()),
                )
                .when(!member.number.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(text_px(12.))
                            .text_color(themed_rgb(tertiary()))
                            .child(member.number.clone()),
                    )
                }),
        )
        .when(member.admin, |el| {
            el.child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .rounded(px(5.))
                    .bg(themed_rgb(FIELD))
                    .text_size(text_px(11.5))
                    .text_color(themed_rgb(SECONDARY))
                    .child("Admin"),
            )
        })
}
