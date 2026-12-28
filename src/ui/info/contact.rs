use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{InfoEvent, InfoPage, quiet, section};
use crate::db::{self, SharedKind};
use crate::images::{Fit, picture};
use crate::links::find_links;
use crate::model::{Chat, Media, Message, initials, tint_for};
use crate::mute::{MuteFor, until_label};
use crate::palette::px;
use crate::palette::*;
use crate::store::Report;
use crate::ui::conversation::REPORT_NOTE;
use crate::ui::parts::{avatar, icon, pressable, text_button};

const TILE: f32 = 84.;
const FIRST_MEDIA: usize = 24;
const MORE_MEDIA: usize = 48;
const FIRST_ROWS: usize = 5;
const MORE_ROWS: usize = 20;

pub(super) struct SharedLists {
    media: Vec<Message>,
    files: Vec<Message>,
    links: Vec<Message>,
    shown_media: usize,
    shown_files: usize,
    shown_links: usize,
    loaded: bool,
}

impl Default for SharedLists {
    fn default() -> Self {
        Self {
            media: Vec::new(),
            files: Vec::new(),
            links: Vec::new(),
            shown_media: FIRST_MEDIA,
            shown_files: FIRST_ROWS,
            shown_links: FIRST_ROWS,
            loaded: false,
        }
    }
}

impl InfoPage {
    pub(super) fn load_shared(&self, cx: &mut Context<Self>) {
        let path = self.store.read(cx).database_path().to_path_buf();
        let chat = self.chat.to_string();
        // One more than is shown, to know whether there is more.
        let wanted = |shown: usize| i64::try_from(shown + 1).unwrap_or(i64::MAX);
        let media = wanted(self.shared.shown_media);
        let files = wanted(self.shared.shown_files);
        let links = wanted(self.shared.shown_links);
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| {
                        Ok((
                            db::shared_in_chat(db, &chat, SharedKind::Media, media)?,
                            db::shared_in_chat(db, &chat, SharedKind::Files, files)?,
                            db::shared_in_chat(db, &chat, SharedKind::Links, links)?,
                        ))
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                match loaded {
                    Ok((media, files, links)) => {
                        this.shared.media = media;
                        this.shared.files = files;
                        this.shared.links = links;
                        this.shared.loaded = true;
                    }
                    Err(error) => log::error!("could not load what was shared: {error}"),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_contact(
        &self,
        chat: &Chat,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut sections = vec![self.render_about(cx)];
        sections.push(self.render_shared_media(window, cx));
        sections.push(self.render_shared_files(cx));
        sections.push(self.render_shared_links(cx));
        sections.push(self.render_common_groups(cx));
        sections.push(self.render_mute(chat, cx));
        sections.push(self.render_block(cx));
        sections
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let info = self.store.read(cx).contact_info(&self.chat);
        let about = info.and_then(|info| info.about.clone());
        let failed = info.is_some_and(|info| info.about_failed);
        let body = match about {
            Some(about) if !about.is_empty() => div().child(about),
            Some(_) => quiet("No about text, or it is not shared with you."),
            None if failed => quiet("Could not load the about text. Check your connection."),
            None => quiet("Loading…"),
        };
        section("info-about", "About".into())
            .child(body)
            .into_any_element()
    }

    fn render_shared_media(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shared.shown_media;
        let tiles: Vec<AnyElement> = self
            .shared
            .media
            .iter()
            .take(shown)
            .enumerate()
            .map(|(ix, message)| media_tile(ix, message, window, cx))
            .collect();
        section("info-media", "Photos and videos".into())
            .when(tiles.is_empty(), |el| {
                el.child(empty_note(self.shared.loaded))
            })
            .child(div().flex().flex_wrap().gap(px(4.)).children(tiles))
            .when(self.shared.media.len() > shown, |el| {
                el.child(
                    more_button("info-more-media", "Show more photos").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.shared.shown_media += MORE_MEDIA;
                            this.load_shared(cx);
                        },
                    )),
                )
            })
            .into_any_element()
    }

    fn render_shared_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shared.shown_files;
        let rows: Vec<AnyElement> = self
            .shared
            .files
            .iter()
            .take(shown)
            .enumerate()
            .map(|(ix, message)| {
                let name = match &message.media {
                    Media::File(file) => file.name.clone(),
                    _ => "File".into(),
                };
                shared_row(("shared-file", ix), "doc", name, message, cx)
            })
            .collect();
        section("info-files", "Files".into())
            .when(rows.is_empty(), |el| {
                el.child(empty_note(self.shared.loaded))
            })
            .child(div().children(rows))
            .when(self.shared.files.len() > shown, |el| {
                el.child(
                    more_button("info-more-files", "Show more files").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.shared.shown_files += MORE_ROWS;
                            this.load_shared(cx);
                        },
                    )),
                )
            })
            .into_any_element()
    }

    fn render_shared_links(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shared.shown_links;
        let rows: Vec<AnyElement> = self
            .shared
            .links
            .iter()
            .take(shown)
            .enumerate()
            .map(|(ix, message)| {
                let text = find_links(&message.text)
                    .first()
                    .map(|link| SharedString::from(message.text[link.clone()].to_string()))
                    .unwrap_or_else(|| message.text.clone());
                shared_row(("shared-link", ix), "link", text, message, cx)
            })
            .collect();
        section("info-links", "Links".into())
            .when(rows.is_empty(), |el| {
                el.child(empty_note(self.shared.loaded))
            })
            .child(div().children(rows))
            .when(self.shared.links.len() > shown, |el| {
                el.child(
                    more_button("info-more-links", "Show more links").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.shared.shown_links += MORE_ROWS;
                            this.load_shared(cx);
                        },
                    )),
                )
            })
            .into_any_element()
    }

    fn render_common_groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let info = self.store.read(cx).contact_info(&self.chat);
        let groups = info.and_then(|info| info.groups.clone());
        let failed = info.is_some_and(|info| info.groups_failed);
        let body = match groups {
            Some(groups) if !groups.is_empty() => {
                div().children(groups.into_iter().enumerate().map(|(ix, group)| {
                    let (jid, name) = (group.jid.to_string(), group.name.to_string());
                    pressable(
                        div().id(("common-group", ix)),
                        Role::Button,
                        format!("Open the group {name}"),
                    )
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(HOVER)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(InfoEvent::OpenChat {
                            jid: jid.clone(),
                            name: name.clone(),
                        });
                    }))
                    .child(avatar(initials(&group.name), tint_for(&group.jid), 30.))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(group.name))
                }))
            }
            Some(_) => quiet("No groups in common."),
            None if failed => quiet("Could not load your groups. Check your connection."),
            None => quiet("Looking for groups…"),
        };
        section("info-groups", "Groups in common".into())
            .child(body)
            .into_any_element()
    }

    fn render_mute(&self, chat: &Chat, cx: &mut Context<Self>) -> AnyElement {
        let buttons = div().flex().flex_wrap().items_center().gap(px(8.));
        let buttons = if chat.muted {
            let now = chrono::Local::now().timestamp();
            let note = chat
                .muted_until
                .map_or_else(|| "Always".to_string(), |until| until_label(until, now));
            buttons
                .child(div().text_color(themed_rgb(SECONDARY)).child(note))
                .child(
                    text_button("info-unmute", "Unmute", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.store.update(cx, |store, cx| store.mute(None, cx));
                        },
                    )),
                )
        } else {
            buttons.children(MuteFor::ALL.into_iter().enumerate().map(|(ix, choice)| {
                text_button(("info-mute", ix), choice.label(), false)
                    .aria_label(format!("Mute: {}", choice.label()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.store
                            .update(cx, |store, cx| store.mute(Some(choice), cx));
                    }))
            }))
        };
        section("info-mute-title", "Mute notifications".into())
            .child(buttons)
            .into_any_element()
    }

    fn render_block(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let blocked = store.blocked();
        let report = store.person_report();
        let block_label = if blocked {
            "Unblock this person"
        } else {
            "Block this person"
        };
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                text_button("info-block", block_label, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.store
                            .update(cx, |store, cx| store.set_blocked(!blocked, cx));
                    },
                )),
            )
            .child(
                text_button("info-report", "Report this person", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.reporting = !this.reporting;
                        this.store.update(cx, |store, _| store.forget_report());
                        cx.notify();
                    },
                )),
            );
        section("info-block-title", "Block and report".into())
            .child(buttons)
            .when(self.reporting, |el| match report {
                Some(Report::Sending) => el.child(quiet("Sending the report…")),
                Some(Report::Sent) => el.child(quiet("WhatsApp received the report.")),
                None => el.child(self.render_report(blocked, cx)),
            })
            .into_any_element()
    }

    fn render_report(&self, blocked: bool, cx: &mut Context<Self>) -> Div {
        let send = |id: &'static str, label: &'static str, block: bool, cx: &mut Context<Self>| {
            text_button(id, label, true).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.store
                    .update(cx, |store, cx| store.report_person(block, cx));
            }))
        };
        let alone = send("info-send-report", "Send report", false, cx);
        let also = (!blocked).then(|| send("info-report-block", "Report and block", true, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(quiet(REPORT_NOTE))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(alone)
                    .children(also),
            )
    }
}

fn empty_note(loaded: bool) -> Div {
    quiet(if loaded { "Nothing yet." } else { "Loading…" })
}

fn more_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    text_button(id, label, false).self_start()
}

fn day(message: &Message) -> String {
    message.sent_at.format("%-d %b %Y").to_string()
}

fn media_tile(
    ix: usize,
    message: &Message,
    window: &Window,
    cx: &mut Context<InfoPage>,
) -> AnyElement {
    let video = matches!(message.media, Media::Video { .. });
    let kind = if video { "Video" } else { "Photo" };
    let label = format!("{kind} of {}, show in chat", day(message));
    let attachment = message.attachment.as_ref();
    let file = attachment
        .and_then(|attachment| attachment.path.as_ref())
        .filter(|_| !video)
        .and_then(|path| picture(path, Fit::Avatar, window, cx));
    let thumb = attachment.and_then(|attachment| attachment.thumb.clone());
    let content = match (file, thumb) {
        (Some(file), _) => img(file)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        (None, Some(thumb)) => img(thumb)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        (None, None) => icon("photo", 20., SECONDARY).into_any_element(),
    };
    let wire = message.wire_id.clone();
    pressable(div().id(("shared-media", ix)), Role::Button, label)
        .relative()
        .size(px(TILE))
        .p(px(3.))
        .flex_none()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
        .on_click(cx.listener(move |_, _, _, cx| {
            if let Some(wire) = &wire {
                cx.emit(InfoEvent::ShowMessage(wire.to_string()));
            }
        }))
        .child(
            div()
                .size_full()
                .rounded(px(6.))
                .overflow_hidden()
                .bg(themed_rgb(FILE_ICON))
                .flex()
                .items_center()
                .justify_center()
                .child(content),
        )
        .when(video, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(8.))
                    .bottom(px(8.))
                    .child(icon("play", 14., STRONG)),
            )
        })
        .into_any_element()
}

fn shared_row(
    id: impl Into<ElementId>,
    glyph: &'static str,
    title: SharedString,
    message: &Message,
    cx: &mut Context<InfoPage>,
) -> AnyElement {
    let note = format!("{} · {}", message.sender.label(), day(message));
    let wire = message.wire_id.clone();
    pressable(
        div().id(id),
        Role::Button,
        format!("{title}, {note}, show in chat"),
    )
    .flex()
    .items_center()
    .gap(px(10.))
    .px(px(8.))
    .py(px(5.))
    .rounded(px(8.))
    .cursor_pointer()
    .hover(|style| style.bg(themed_rgb(HOVER)))
    .on_click(cx.listener(move |_, _, _, cx| {
        if let Some(wire) = &wire {
            cx.emit(InfoEvent::ShowMessage(wire.to_string()));
        }
    }))
    .child(icon(glyph, 17., SECONDARY))
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .child(div().truncate().child(title))
            .child(
                div()
                    .text_size(text_px(12.))
                    .text_color(themed_rgb(tertiary()))
                    .child(note),
            ),
    )
    .into_any_element()
}
