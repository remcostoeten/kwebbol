use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_channel::Sender;
use whatsapp_rust::prelude::*;
use whatsapp_rust::types::call::{CallAction, IncomingCall};
use whatsapp_rust::voip::{CallEvent, CallHandle};

use crate::call_audio::{self, AudioStreams, CallAudio};
use crate::wa::Inbound;

const UNANSWERED_AFTER: Duration = Duration::from_secs(60);
const SETUP_LIMIT: Duration = Duration::from_secs(20);

pub enum CallUpdate {
    Ringing {
        call_id: String,
        chat: String,
        video: bool,
    },
    Calling {
        chat: String,
    },
    Connected,
    Muted(bool),
    Ended,
}

enum Line {
    Idle,
    Ringing(Box<IncomingCall>),
    Starting,
    Active {
        handle: CallHandle,
        _streams: AudioStreams,
    },
}

struct State {
    line: Line,
    turn: u64,
}

impl State {
    fn set(&mut self, line: Line) -> u64 {
        self.line = line;
        self.turn += 1;
        self.turn
    }
}

#[derive(Clone)]
pub(crate) struct Calls {
    client: Arc<Client>,
    state: Arc<Mutex<State>>,
    inbound: Sender<Inbound>,
}

impl Calls {
    pub(crate) fn new(client: Arc<Client>, inbound: Sender<Inbound>) -> Self {
        Self {
            client,
            state: Arc::new(Mutex::new(State {
                line: Line::Idle,
                turn: 0,
            })),
            inbound,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn tell(&self, update: CallUpdate) {
        self.inbound.try_send(Inbound::Call(update)).ok();
    }

    fn fail(&self, message: String) {
        self.inbound.try_send(Inbound::Error(message)).ok();
    }

    pub(crate) fn ring(&self, call: &IncomingCall, chat: String) {
        let CallAction::Offer { call_id, is_video, group_jid, .. } = &call.action else {
            return;
        };
        if call.offline || group_jid.is_some() || call.group.is_some() {
            return;
        }
        let mut state = self.lock();
        if !matches!(state.line, Line::Idle) {
            return;
        }
        state.set(Line::Ringing(Box::new(call.clone())));
        self.tell(CallUpdate::Ringing {
            call_id: call_id.clone(),
            chat,
            video: *is_video,
        });
    }

    pub(crate) fn stop_ringing(&self, call_id: &str) {
        if self.take_ringing(call_id, Line::Idle).is_some() {
            self.tell(CallUpdate::Ended);
        }
    }

    fn take_ringing(&self, call_id: &str, next: Line) -> Option<(Box<IncomingCall>, u64)> {
        let mut state = self.lock();
        let Line::Ringing(call) = &state.line else {
            return None;
        };
        if call.action.call_id() != call_id {
            return None;
        }
        let call = call.clone();
        let turn = state.set(next);
        Some((call, turn))
    }

    pub(crate) fn reject(&self, call_id: &str) {
        let Some((call, _)) = self.take_ringing(call_id, Line::Idle) else {
            return;
        };
        self.tell(CallUpdate::Ended);
        let calls = self.clone();
        tokio::spawn(async move {
            if let Err(error) = calls.client.voip().reject(&call).await {
                calls.fail(format!("Could not decline the call: {error}"));
            }
        });
    }

    pub(crate) fn accept(&self, call_id: &str, microphone: String) {
        let Some((call, turn)) = self.take_ringing(call_id, Line::Starting) else {
            return;
        };
        let calls = self.clone();
        tokio::spawn(async move {
            let started = tokio::time::timeout(SETUP_LIMIT, async {
                let audio = calls.open_audio(microphone).await?;
                calls
                    .client
                    .voip()
                    .accept(&call)
                    .audio_opus(audio.microphone, audio.speaker)
                    .start()
                    .await
                    .map(|handle| (handle, audio.streams))
                    .map_err(|error| format!("Could not answer the call: {error}"))
            })
            .await;
            calls.run(turn, started.unwrap_or_else(|_| Err("Answering the call took too long".to_string()))).await;
        });
    }

    pub(crate) fn dial(&self, chat: String, microphone: String) {
        let Ok(peer) = chat.parse::<Jid>() else {
            self.fail("This chat cannot be called".to_string());
            return;
        };
        if !self.client.is_logged_in() {
            self.fail("Kwebbol is not connected to WhatsApp, try again in a moment".to_string());
            return;
        }
        let turn = {
            let mut state = self.lock();
            if !matches!(state.line, Line::Idle) {
                self.fail("You are already in a call".to_string());
                return;
            }
            state.set(Line::Starting)
        };
        self.tell(CallUpdate::Calling { chat });
        let calls = self.clone();
        tokio::spawn(async move {
            let started = tokio::time::timeout(SETUP_LIMIT, async {
                let audio = calls.open_audio(microphone).await?;
                calls
                    .client
                    .voip()
                    .call(&peer)
                    .audio_opus(audio.microphone, audio.speaker)
                    .start()
                    .await
                    .map(|handle| (handle, audio.streams))
                    .map_err(|error| format!("Could not start the call: {error}"))
            })
            .await;
            calls.run(turn, started.unwrap_or_else(|_| Err("Starting the call took too long".to_string()))).await;
        });
    }

    async fn open_audio(&self, microphone: String) -> Result<CallAudio, String> {
        let inbound = self.inbound.clone();
        tokio::task::spawn_blocking(move || {
            call_audio::start(&microphone, move |message| {
                inbound.try_send(Inbound::Error(message)).ok();
            })
        })
        .await
        .map_err(|error| format!("Could not open the audio devices: {error}"))?
    }

    async fn run(&self, turn: u64, started: Result<(CallHandle, AudioStreams), String>) {
        let (handle, streams) = match started {
            Ok(started) => started,
            Err(error) => {
                if self.finish(turn) {
                    self.fail(error);
                }
                return;
            }
        };
        let live = {
            let mut state = self.lock();
            let current = state.turn == turn;
            if current {
                state.line = Line::Active {
                    handle: handle.clone(),
                    _streams: streams,
                };
            }
            current
        };
        if !live {
            handle.terminate().await;
            return;
        }
        if let Some(problem) = self.follow(&handle).await {
            self.fail(problem);
        }
        self.finish(turn);
    }

    async fn follow(&self, handle: &CallHandle) -> Option<String> {
        let mut events = handle.take_events()?;
        let unanswered = tokio::time::sleep(UNANSWERED_AFTER);
        tokio::pin!(unanswered);
        let mut connected = false;
        loop {
            tokio::select! {
                _ = handle.wait_ended() => return None,
                _ = &mut unanswered, if !connected => {
                    handle.terminate().await;
                    return Some("The call was not answered".to_string());
                }
                event = events.recv() => match event {
                    Ok(CallEvent::MediaConnected) => {
                        connected = true;
                        self.tell(CallUpdate::Connected);
                        if handle.is_muted() {
                            handle.set_muted(true).await.ok();
                        }
                    }
                    Ok(CallEvent::RelayAllocateFailed(code)) => {
                        handle.terminate().await;
                        return Some(format!("WhatsApp refused the call connection ({code})"));
                    }
                    Ok(CallEvent::RelayAllocateTimedOut | CallEvent::RelayReconnectTimedOut) => {
                        handle.terminate().await;
                        return Some("The call connection was lost".to_string());
                    }
                    Ok(CallEvent::MediaSetupFailed(reason)) => {
                        handle.terminate().await;
                        return Some(format!("Could not set up the call: {reason}"));
                    }
                    Ok(_) => {}
                    Err(_) => {
                        handle.wait_ended().await;
                        return None;
                    }
                },
            }
        }
    }

    fn finish(&self, turn: u64) -> bool {
        let mut state = self.lock();
        if state.turn != turn {
            return false;
        }
        state.set(Line::Idle);
        self.tell(CallUpdate::Ended);
        true
    }

    pub(crate) fn hang_up(&self) {
        let mut state = self.lock();
        let handle = match &state.line {
            Line::Active { handle, .. } => Some(handle.clone()),
            Line::Starting => None,
            Line::Idle | Line::Ringing(_) => return,
        };
        state.set(Line::Idle);
        self.tell(CallUpdate::Ended);
        if let Some(handle) = handle {
            tokio::spawn(async move {
                handle.terminate().await;
            });
        }
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        let handle = match &self.lock().line {
            Line::Active { handle, .. } => handle.clone(),
            _ => return,
        };
        let calls = self.clone();
        tokio::spawn(async move {
            if let Err(error) = handle.set_muted(muted).await {
                calls.fail(format!("The other side may not see that you changed mute: {error}"));
            }
            calls.tell(CallUpdate::Muted(handle.is_muted()));
        });
    }
}
