use super::*;

pub(super) fn waveform(sent: &[u8]) -> Vec<f32> {
    let levels: Vec<f32> = sent.iter().map(|bar| (*bar as f32 / 100.).min(1.)).collect();
    bars(&levels, BUBBLE_BARS)
        .into_iter()
        .map(|level| BUBBLE_BAR_LOW + level * BUBBLE_BAR_GROWTH)
        .collect()
}

pub(super) fn decrypt_voice(path: &str) -> Result<Arc<[u8]>, String> {
    crate::security::data_key()
        .and_then(|key| crate::security::read_media_file(Path::new(path), &key))
        .map(Arc::from)
        .map_err(|_| "Could not read this voice note".to_string())
}

pub(super) fn end_child(child: Option<Child>) {
    if let Some(mut child) = child {
        child.kill().ok();
        child.wait().ok();
    }
}

pub(super) fn play(bytes: Arc<[u8]>, from: f32, speed: f32) -> Result<Child, String> {
    let filter = playback_filter(from, speed);
    let mut child = program("ffplay")
        .args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-af", filter.as_str(), "-i", "pipe:0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Voice notes need ffplay, install ffmpeg to hear them".to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    Ok(child)
}

impl Conversation {
    pub(super) fn keep_recording(&mut self, previous: Option<ChatId>, cx: &mut Context<Self>) {
        self.pause_recording(cx);
        if let (Some(previous), Some(recorder)) = (previous, self.recorder.take()) {
            self.kept_recorders.insert(previous, recorder);
        }
        match &self.chat_id {
            Some(id) => self.recorder = self.kept_recorders.remove(id),
            None if !self.store.read(cx).linked() => self.kept_recorders.clear(),
            None => {}
        }
    }

    pub(super) fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let keep = this.update(cx, |this, cx| {
                    if let Some(child) = this.playing.as_mut().and_then(|playing| playing.child.as_mut())
                        && !matches!(child.try_wait(), Ok(None))
                    {
                        this.playing = None;
                    }
                    cx.notify();
                    this.playing.as_ref().is_some_and(Playing::running)
                });
                if !keep.unwrap_or(false) {
                    this.update(cx, |this, _| this.ticker = None).ok();
                    break;
                }
            }
        }));
    }

    pub(super) fn start_playback(&mut self, id: MessageId, path: SharedString, cx: &mut Context<Self>) {
        self.stop_playback(cx);
        let turn = self.play_turn;
        let from = self
            .play_from
            .take()
            .filter(|(wanted, _)| *wanted == id)
            .map_or(0., |(_, from)| from);
        let speed = self.voice_speed;
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move {
                    let audio = decrypt_voice(&path)?;
                    let child = play(audio.clone(), from, speed)?;
                    Ok::<_, String>((audio, child))
                })
                .await;
            this.update(cx, |this, cx| match started {
                Ok((audio, child)) if this.play_turn == turn => {
                    this.playing = Some(Playing {
                        id,
                        audio,
                        child: Some(child),
                        offset: from,
                        since: Some(Instant::now()),
                    });
                    this.ensure_ticker(cx);
                    cx.notify();
                }
                Ok((_, child)) => end_child(Some(child)),
                Err(problem) => this.store.update(cx, |store, cx| store.report_error(problem, cx)),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn restart_playback(&mut self, from: f32, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        let turn = self.play_turn;
        let speed = self.voice_speed;
        let Some(playing) = self.playing.as_mut() else {
            return;
        };
        end_child(playing.child.take());
        playing.offset = from;
        playing.since = Some(Instant::now());
        let audio = playing.audio.clone();
        self.ensure_ticker(cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move { play(audio, from, speed) })
                .await;
            this.update(cx, |this, cx| match started {
                Ok(child) if this.play_turn == turn => {
                    if let Some(playing) = this.playing.as_mut() {
                        playing.child = Some(child);
                    }
                }
                Ok(child) => end_child(Some(child)),
                Err(problem) => {
                    if this.play_turn == turn {
                        this.playing = None;
                        cx.notify();
                    }
                    this.store.update(cx, |store, cx| store.report_error(problem, cx));
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn pause_playback(&mut self, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        let speed = self.voice_speed;
        if let Some(playing) = self.playing.as_mut() {
            playing.offset = playing.position(speed);
            playing.since = None;
            end_child(playing.child.take());
            cx.notify();
        }
    }

    pub(super) fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        if let Some(playing) = self.playing.take() {
            end_child(playing.child);
            cx.notify();
        }
    }

    pub(super) fn toggle_playback(&mut self, id: MessageId, cx: &mut Context<Self>) {
        let current = self.playing.as_ref().filter(|p| p.id == id).map(|p| (p.running(), p.offset));
        match current {
            Some((true, _)) => return self.pause_playback(cx),
            Some((false, from)) => return self.restart_playback(from, cx),
            None => {}
        }
        self.store
            .update(cx, |store, cx| store.download(id, AfterDownload::Play, cx));
        if let Some((id, path)) = self.store.update(cx, |store, _| store.take_play_request()) {
            self.start_playback(id, path, cx);
        }
        cx.notify();
    }

    pub(super) fn seek_voice(&mut self, id: MessageId, to: f32, cx: &mut Context<Self>) {
        let to = to.max(0.);
        let running = self.playing.as_ref().filter(|p| p.id == id).map(Playing::running);
        match running {
            Some(true) => self.restart_playback(to, cx),
            Some(false) => {
                if let Some(playing) = self.playing.as_mut() {
                    playing.offset = to;
                }
                cx.notify();
            }
            None => {
                self.play_from = Some((id, to));
                self.toggle_playback(id, cx);
            }
        }
    }

    pub(super) fn skip_voice(&mut self, id: MessageId, by: f32, length: f32, cx: &mut Context<Self>) {
        let speed = self.voice_speed;
        let Some(at) = self.playing.as_ref().filter(|p| p.id == id).map(|p| p.position(speed)) else {
            return;
        };
        self.seek_voice(id, (at + by).min(length), cx);
    }

    pub(super) fn change_voice_speed(&mut self, cx: &mut Context<Self>) {
        let at = self
            .playing
            .as_ref()
            .filter(|p| p.running())
            .map(|p| p.position(self.voice_speed));
        self.voice_speed = next_speed(self.voice_speed);
        match at {
            Some(at) => self.restart_playback(at, cx),
            None => cx.notify(),
        }
    }

    pub fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        window.focus(&self.focus, cx);
        if let Some((recorder, _)) = &self.recorder {
            recorder.update(cx, |recorder, cx| recorder.toggle(cx));
            return;
        }
        self.stop_playback(cx);
        let recorder = cx.new(|cx| Recorder::new(self.store.clone(), cx));
        let events = cx.subscribe_in(&recorder, window, move |this, recorder, event, window, cx| match event {
            RecorderEvent::Send => this.send_recording(chat.clone(), recorder.clone(), cx),
            RecorderEvent::Deleted => {
                this.drop_recorder(&chat, cx);
                this.focus_composer(window, cx);
            }
        });
        self.recorder = Some((recorder, events));
        cx.notify();
    }

    pub(super) fn drop_recorder(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        if self.chat_id.as_ref() == Some(chat) {
            self.recorder = None;
        } else {
            self.kept_recorders.remove(chat);
        }
        cx.notify();
    }

    pub(super) fn send_recording(&mut self, chat: ChatId, recorder: Entity<Recorder>, cx: &mut Context<Self>) {
        let Some((samples, note)) = recorder.update(cx, |recorder, cx| recorder.prepare(cx)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let saved = cx.background_executor().spawn(async move { save_recording(&samples) }).await;
            this.update(cx, |this, cx| match saved {
                Ok(path) => {
                    this.drop_recorder(&chat, cx);
                    this.store
                        .update(cx, |store, cx| {
                            let details = FileDetails {
                                voice: Some(note),
                                ..Default::default()
                            };
                            store.send_file(&chat, &path, details, cx)
                        });
                    if this.chat_id.as_ref() == Some(&chat) {
                        this.list.scroll_to_end();
                    }
                }
                Err(problem) => {
                    recorder.update(cx, |recorder, cx| recorder.send_failed(cx));
                    this.store.update(cx, |store, cx| {
                        store.report_error(format!("The voice note was not sent: {problem}"), cx)
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn voice_note(
        &self,
        id: MessageId,
        note: &VoiceNote,
        nest: u32,
        status: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let playing = self.playing.as_ref().filter(|p| p.id == id);
        let running = playing.is_some_and(Playing::running);
        let seconds = note.seconds;
        let total = seconds.max(1) as f32;
        let at = playing.map_or(0., |p| p.position(self.voice_speed)).min(total);
        let bars = waveform(&note.waveform);
        let lit = ((at / total).min(1.) * bars.len() as f32) as usize;
        let label: SharedString = if !status.is_empty() {
            status
        } else if playing.is_some() {
            duration(at as u32).into()
        } else {
            duration(seconds).into()
        };
        let speed = speed_label(self.voice_speed);
        let next = speed_label(next_speed(self.voice_speed));
        let wave_bounds = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = wave_bounds.clone();
        let entity = cx.entity().downgrade();
        let entity_back = entity.clone();
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(6.))
            .pr(px(10.))
            .py(px(6.))
            .rounded(px(22.))
            .bg(themed_rgb(nest))
            .child(
                pressable(
                    div().id(SharedString::from(format!("play-{id}"))),
                    Role::Button,
                    if running {
                        "Pause voice note"
                    } else if playing.is_some() {
                        "Continue voice note"
                    } else {
                        "Play voice note"
                    },
                )
                    .size(px(32.))
                    .flex_none()
                    .rounded_full()
                    .bg(themed_rgb(ACCENT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_playback(id, cx)))
                    .child(icon(if running { "pause" } else { "play" }, 15., ON_ACCENT)),
            )
            .child(
                pressable(
                    div().id(SharedString::from(format!("wave-{id}"))),
                    Role::Slider,
                    "Voice note position",
                )
                    .aria_value(format!("{} of {}", duration(at as u32), duration(seconds)))
                    .aria_numeric_value(at as f64)
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(seconds as f64)
                    .aria_numeric_value_step(SKIP_SECONDS as f64)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(28.))
                    .px(px(2.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        let x = match event {
                            ClickEvent::Mouse(event) => event.up.position.x,
                            ClickEvent::Touch(event) => event.position.x,
                            ClickEvent::Keyboard(_) => return,
                        };
                        let bounds = measured.get();
                        let width = f32::from(bounds.size.width);
                        if width <= 0. {
                            return;
                        }
                        let fraction = (f32::from(x - bounds.left()) / width).clamp(0., 1.);
                        this.seek_voice(id, fraction * seconds as f32, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        let by = match event.keystroke.key.as_str() {
                            "left" => -SKIP_SECONDS,
                            "right" => SKIP_SECONDS,
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.skip_voice(id, by, seconds as f32, cx);
                    }))
                    .on_a11y_action(AccessibleAction::Increment, move |_, _, cx| {
                        entity
                            .update(cx, |this, cx| this.skip_voice(id, SKIP_SECONDS, seconds as f32, cx))
                            .ok();
                    })
                    .on_a11y_action(AccessibleAction::Decrement, move |_, _, cx| {
                        entity_back
                            .update(cx, |this, cx| this.skip_voice(id, -SKIP_SECONDS, seconds as f32, cx))
                            .ok();
                    })
                    .child(
                        canvas(move |bounds, _, _| wave_bounds.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .children(bars.into_iter().enumerate().map(|(ix, height)| {
                        div()
                            .w(px(3.))
                            .h(px(height))
                            .rounded(px(2.))
                            .bg(themed_rgb(if ix < lit { STRONG } else { WAVE }))
                    })),
            )
            .child(
                div()
                    .min_w(px(28.))
                    .text_size(text_px(12.))
                    .text_color(themed_rgb(SECONDARY))
                    .child(label),
            )
            .child(
                pressable(
                    div().id(SharedString::from(format!("speed-{id}"))),
                    Role::Button,
                    format!("Playback speed {speed}, change to {next}"),
                )
                    .flex_none()
                    .min_w(px(36.))
                    .h(px(22.))
                    .px(px(6.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(text_px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(themed_rgb(SECONDARY))
                    .hover(|style| style.bg(themed_rgb(ICON_HOVER)).text_color(themed_rgb(STRONG)))
                    .on_click(cx.listener(|this, _, _, cx| this.change_voice_speed(cx)))
                    .child(speed),
            )
    }
}
