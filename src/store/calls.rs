use super::*;

impl Store {
    /**
     * @name call
     * @description The call that is ringing or running, if there is one.
     *
     * @example
     * if let Some(call) = store.call() { println!("{}", call.chat); }
     */
    pub fn call(&self) -> Option<&Call> {
        self.call.as_ref()
    }

    /**
     * @name start_call
     * @description Calls the person in the open chat. Does nothing in groups or during another call.
     *
     * @example
     * store.start_call(cx);
     */
    pub fn start_call(&mut self, cx: &mut Context<Self>) {
        if self.stopped.is_some() {
            self.report_error("Could not start the call. Connect to WhatsApp first.", cx);
            return;
        }
        let Some(chat) = self.current().filter(|chat| !chat.group && self.call.is_none()) else {
            return;
        };
        self.bridge.send(Command::StartCall {
            chat: chat.id.to_string(),
            microphone: self.settings.microphone.clone(),
        });
        self.changed(cx);
    }

    /**
     * @name answer_call
     * @description Answers the ringing call with audio.
     *
     * @example
     * store.answer_call(cx);
     */
    pub fn answer_call(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.as_mut()
            && let CallPhase::Ringing { call_id, .. } = &call.phase
        {
            self.bridge.send(Command::AcceptCall {
                call_id: call_id.clone(),
                microphone: self.settings.microphone.clone(),
            });
            call.phase = CallPhase::Connecting;
            self.changed(cx);
        }
    }

    /**
     * @name end_call
     * @description Declines a ringing call or hangs up the current one.
     *
     * @example
     * store.end_call(cx);
     */
    pub fn end_call(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.take() else {
            return;
        };
        self.bridge.send(match call.phase {
            CallPhase::Ringing { call_id, .. } => Command::RejectCall { call_id },
            _ => Command::EndCall,
        });
        self.changed(cx);
    }

    /**
     * @name toggle_call_mute
     * @description Mutes or unmutes the microphone in the current call.
     *
     * @example
     * store.toggle_call_mute(cx);
     */
    pub fn toggle_call_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.as_mut() {
            call.muted = !call.muted;
            self.bridge.send(Command::SetCallMuted(call.muted));
            self.changed(cx);
        }
    }

    /**
     * @name status_post
     * @description How far the last status post got.
     *
     * @example
     * let sending = *store.status_post() == StatusPost::Sending;
     */
    pub fn status_post(&self) -> &StatusPost {
        &self.status_post
    }

    /**
     * @name post_status
     * @description Posts a text status that only the given contacts can see.
     *
     * @example
     * store.post_status("On holiday".into(), vec!["31612345678@s.whatsapp.net".into()], cx);
     */
    pub fn post_status(&mut self, text: String, recipients: Vec<String>, cx: &mut Context<Self>) {
        if self.status_post == StatusPost::Sending {
            return;
        }
        self.status_post = StatusPost::Sending;
        self.bridge.send(Command::SendStatus { text, recipients });
        self.changed(cx);
    }

    /**
     * @name reset_status_post
     * @description Clears the result of the last status post, unless it is still being sent.
     *
     * @example
     * store.reset_status_post(cx);
     */
    pub fn reset_status_post(&mut self, cx: &mut Context<Self>) {
        if self.status_post != StatusPost::Sending {
            self.status_post = StatusPost::Draft;
            self.changed(cx);
        }
    }

    pub(super) fn apply_call(&mut self, update: CallUpdate, cx: &mut Context<Self>) {
        match update {
            CallUpdate::Ringing { call_id, chat, video } => {
                let title = self.chat_label(&chat);
                let avatar = self
                    .chat(&chat)
                    .and_then(|chat| chat.avatar.as_ref())
                    .map(|path| path.to_string());
                let chat = ChatId::from(chat);
                self.call = Some(Call {
                    chat: chat.clone(),
                    phase: CallPhase::Ringing { call_id, video },
                    muted: false,
                });
                cx.emit(StoreEvent::Ringing(Notice {
                    chat,
                    title: title.to_string(),
                    body: if video { "Incoming video call" } else { "Incoming voice call" }.to_string(),
                    avatar,
                }));
            }
            CallUpdate::Calling { chat } => {
                self.call = Some(Call {
                    chat: chat.into(),
                    phase: CallPhase::Calling,
                    muted: false,
                });
            }
            CallUpdate::Connected => {
                if let Some(call) = self.call.as_mut() {
                    call.phase = CallPhase::Connected(Instant::now());
                }
            }
            CallUpdate::Muted(muted) => {
                if let Some(call) = self.call.as_mut() {
                    call.muted = muted;
                }
            }
            CallUpdate::Ended => self.call = None,
        }
    }
}
