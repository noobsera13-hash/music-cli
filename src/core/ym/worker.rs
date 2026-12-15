use super::api::{self, ResolvedYmStream, TokenPoll};
use super::model::{DeviceCode, YmAccountInfo, YmPlaylist, YmTrackItem};
use super::secrets::{StoredYmSession, YmSecretStore};
use crate::core::types::RequestId;
use crossbeam_channel::{Receiver, Sender};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub enum YmRequest {
    LoadSession,
    StartDeviceAuth {
        request_id: RequestId,
    },
    CancelDeviceAuth,
    SignInWithToken {
        token: String,
    },
    SignOut,
    Search {
        request_id: RequestId,
        query: String,
    },
    LoadWave {
        request_id: RequestId,
        queue: Vec<String>,
        append: bool,
    },
    WaveFeedback {
        batch_id: Option<String>,
        event_type: String,
        track_id: Option<String>,
        total_played_seconds: Option<f64>,
    },
    SetLiked {
        request_id: RequestId,
        item: YmTrackItem,
        liked: bool,
    },
    LoadLikes {
        request_id: RequestId,
    },
    LoadPlaylists {
        request_id: RequestId,
    },
    LoadPlaylistTracks {
        request_id: RequestId,
        kind: u32,
        title: String,
    },
    ResolveTrack {
        request_id: RequestId,
        item: YmTrackItem,
    },
}

pub enum YmResponse {
    SessionRestored(Option<YmAccountInfo>),
    DeviceCodeReady {
        request_id: RequestId,
        code: DeviceCode,
    },
    SignedIn {
        account: YmAccountInfo,
    },
    SignedOut,
    AuthError {
        message: String,
    },
    SearchResults {
        request_id: RequestId,
        tracks: Result<Vec<YmTrackItem>, String>,
    },
    WaveResults {
        request_id: RequestId,
        append: bool,
        result: Result<api::WaveBatch, String>,
    },
    LikeChanged {
        request_id: RequestId,
        item: YmTrackItem,
        liked: bool,
        result: Result<(), String>,
    },
    LikesResults {
        request_id: RequestId,
        result: Result<Vec<YmTrackItem>, String>,
    },
    PlaylistsResults {
        request_id: RequestId,
        result: Result<Vec<YmPlaylist>, String>,
    },
    PlaylistTracksResults {
        request_id: RequestId,
        kind: u32,
        title: String,
        result: Result<Vec<YmTrackItem>, String>,
    },
    TrackResolved {
        request_id: RequestId,
        item: YmTrackItem,
        result: Result<ResolvedYmStream, String>,
    },
}

pub fn spawn_ym_worker(config_dir: PathBuf) -> (Sender<YmRequest>, Receiver<YmResponse>) {
    let (req_tx, req_rx) = crossbeam_channel::unbounded();
    let (res_tx, res_rx) = crossbeam_channel::unbounded();
    std::thread::Builder::new()
        .name("ym-worker".into())
        .spawn(move || run_worker(config_dir, req_rx, res_tx))
        .expect("failed to spawn ym-worker");
    (req_tx, res_rx)
}

fn run_worker(config_dir: PathBuf, req_rx: Receiver<YmRequest>, res_tx: Sender<YmResponse>) {
    let agent = api::agent();
    let mut rotor = api::Rotor::default();
    let mut rotor_token = None;
    let store = YmSecretStore::new(&config_dir);
    let mut token: Option<String> = None;
    let mut account: Option<YmAccountInfo> = None;
    let mut poll_cancel: Option<Arc<AtomicBool>> = None;

    while let Ok(request) = req_rx.recv() {
        match request {
            YmRequest::LoadSession => match store.load() {
                Ok(Some(stored)) if !stored.token.trim().is_empty() => {
                    let loaded_token = stored.token.clone();
                    let info = stored.uid.map(|uid| YmAccountInfo {
                        uid,
                        login: stored.login.unwrap_or_default(),
                        display_name: stored.display_name.unwrap_or_else(|| format!("uid:{uid}")),
                        has_plus: stored.has_plus,
                    });
                    token = Some(loaded_token.clone());
                    account = info.clone();
                    if info.is_some() {
                        let _ = res_tx.send(YmResponse::SessionRestored(info));
                    } else if let Ok(fetched) = api::fetch_account_status(&agent, &loaded_token) {
                        let _ = store.save(&StoredYmSession {
                            token: loaded_token,
                            uid: Some(fetched.uid),
                            login: Some(fetched.login.clone()),
                            display_name: Some(fetched.display_name.clone()),
                            has_plus: fetched.has_plus,
                        });
                        account = Some(fetched.clone());
                        let _ = res_tx.send(YmResponse::SessionRestored(Some(fetched)));
                    } else {
                        let _ = res_tx.send(YmResponse::SessionRestored(None));
                    }
                }
                _ => {
                    let _ = res_tx.send(YmResponse::SessionRestored(None));
                }
            },
            YmRequest::CancelDeviceAuth => {
                if let Some(cancel) = poll_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            YmRequest::StartDeviceAuth { request_id } => {
                if let Some(cancel) = poll_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                match api::request_device_code(&agent) {
                    Ok(code) => {
                        let _ = res_tx.send(YmResponse::DeviceCodeReady {
                            request_id,
                            code: code.clone(),
                        });
                        let cancel = Arc::new(AtomicBool::new(false));
                        poll_cancel = Some(cancel.clone());
                        let poll_tx = res_tx.clone();
                        let poll_dir = config_dir.clone();
                        std::thread::Builder::new()
                            .name("ym-oauth-poll".into())
                            .spawn(move || {
                                poll_device_auth(poll_dir, code, cancel, poll_tx);
                            })
                            .ok();
                    }
                    Err(message) => {
                        let _ = res_tx.send(YmResponse::AuthError { message });
                    }
                }
            }
            YmRequest::SignInWithToken { token: raw_token } => {
                if let Some(cancel) = poll_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                let cleaned = raw_token
                    .trim()
                    .trim_start_matches("OAuth ")
                    .trim()
                    .to_string();
                if cleaned.is_empty() {
                    let _ = res_tx.send(YmResponse::AuthError {
                        message: "Вставь OAuth-токен Яндекс Музыки".into(),
                    });
                    continue;
                }
                match api::fetch_account_status(&agent, &cleaned) {
                    Ok(info) => {
                        let _ = store.save(&StoredYmSession {
                            token: cleaned.clone(),
                            uid: Some(info.uid),
                            login: Some(info.login.clone()),
                            display_name: Some(info.display_name.clone()),
                            has_plus: info.has_plus,
                        });
                        token = Some(cleaned);
                        account = Some(info.clone());
                        let _ = res_tx.send(YmResponse::SignedIn { account: info });
                    }
                    Err(message) => {
                        let _ = res_tx.send(YmResponse::AuthError { message });
                    }
                }
            }
            YmRequest::SignOut => {
                if let Some(cancel) = poll_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                token = None;
                account = None;
                rotor = api::Rotor::default();
                rotor_token = None;
                let _ = store.clear();
                let _ = res_tx.send(YmResponse::SignedOut);
            }
            YmRequest::Search { request_id, query } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let tracks = api::search(&agent, &query, token.as_deref());
                let _ = res_tx.send(YmResponse::SearchResults { request_id, tracks });
            }
            YmRequest::LoadWave {
                request_id,
                queue,
                append,
            } => {
                sync_token_from_store(&store, &mut token, &mut account);
                if rotor_token != token {
                    rotor = api::Rotor::default();
                    rotor_token.clone_from(&token);
                }
                let result = match token.as_deref() {
                    Some(tok) => rotor.load(&agent, tok, &queue, append),
                    None => Err("Для «Моей волны» войди в Яндекс Музыку (L)".into()),
                };
                let _ = res_tx.send(YmResponse::WaveResults {
                    request_id,
                    append,
                    result,
                });
            }
            YmRequest::WaveFeedback {
                batch_id,
                event_type,
                track_id,
                total_played_seconds,
            } => {
                sync_token_from_store(&store, &mut token, &mut account);
                if let Some(tok) = token.as_deref().filter(|_| token == rotor_token) {
                    rotor.feedback(
                        &agent,
                        tok,
                        batch_id.as_deref(),
                        &event_type,
                        track_id.as_deref(),
                        total_played_seconds,
                    );
                }
            }
            YmRequest::SetLiked {
                request_id,
                item,
                liked,
            } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let result = ensure_uid(&agent, &store, &mut token, &mut account).and_then(
                    |(uid, token)| api::set_track_liked(&agent, uid, &token, &item.api_id(), liked),
                );
                let _ = res_tx.send(YmResponse::LikeChanged {
                    request_id,
                    item,
                    liked,
                    result,
                });
            }
            YmRequest::LoadLikes { request_id } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let result = match ensure_uid(&agent, &store, &mut token, &mut account) {
                    Ok((uid, tok)) => api::fetch_likes_tracks(&agent, uid, &tok),
                    Err(err) => Err(err),
                };
                let _ = res_tx.send(YmResponse::LikesResults { request_id, result });
            }
            YmRequest::LoadPlaylists { request_id } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let result = match ensure_uid(&agent, &store, &mut token, &mut account) {
                    Ok((uid, tok)) => api::fetch_playlists(&agent, uid, &tok),
                    Err(err) => Err(err),
                };
                let _ = res_tx.send(YmResponse::PlaylistsResults { request_id, result });
            }
            YmRequest::LoadPlaylistTracks {
                request_id,
                kind,
                title,
            } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let result = match ensure_uid(&agent, &store, &mut token, &mut account) {
                    Ok((uid, tok)) => api::fetch_playlist_tracks(&agent, uid, kind, &tok),
                    Err(err) => Err(err),
                };
                let _ = res_tx.send(YmResponse::PlaylistTracksResults {
                    request_id,
                    kind,
                    title,
                    result,
                });
            }
            YmRequest::ResolveTrack { request_id, item } => {
                sync_token_from_store(&store, &mut token, &mut account);
                let result = api::resolve_stream(&agent, &item, token.as_deref());
                let _ = res_tx.send(YmResponse::TrackResolved {
                    request_id,
                    item,
                    result,
                });
            }
        }
    }
}

fn sync_token_from_store(
    store: &YmSecretStore,
    token: &mut Option<String>,
    account: &mut Option<YmAccountInfo>,
) {
    if token.is_some() {
        return;
    }
    if let Ok(Some(stored)) = store.load()
        && !stored.token.trim().is_empty()
    {
        *token = Some(stored.token);
        if let Some(uid) = stored.uid {
            *account = Some(YmAccountInfo {
                uid,
                login: stored.login.unwrap_or_default(),
                display_name: stored.display_name.unwrap_or_else(|| format!("uid:{uid}")),
                has_plus: stored.has_plus,
            });
        }
    }
}

fn ensure_uid(
    agent: &ureq::Agent,
    store: &YmSecretStore,
    token: &mut Option<String>,
    account: &mut Option<YmAccountInfo>,
) -> Result<(u64, String), String> {
    let Some(tok) = token.clone() else {
        return Err("Войди в Яндекс Музыку (нажми L)".into());
    };
    if let Some(info) = account.as_ref() {
        return Ok((info.uid, tok));
    }
    let info = api::fetch_account_status(agent, &tok)?;
    let _ = store.save(&StoredYmSession {
        token: tok.clone(),
        uid: Some(info.uid),
        login: Some(info.login.clone()),
        display_name: Some(info.display_name.clone()),
        has_plus: info.has_plus,
    });
    let uid = info.uid;
    *account = Some(info);
    Ok((uid, tok))
}

fn poll_device_auth(
    config_dir: PathBuf,
    code: DeviceCode,
    cancel: Arc<AtomicBool>,
    res_tx: Sender<YmResponse>,
) {
    let agent = api::agent();
    let store = YmSecretStore::new(&config_dir);
    let deadline = Instant::now() + Duration::from_secs(code.expires_in.clamp(30, 900));
    let interval = Duration::from_secs(code.interval.clamp(2, 15));

    while Instant::now() < deadline {
        for _ in 0..((interval.as_millis() / 200).max(1)) {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match api::poll_token(&agent, &code.device_code) {
            Ok(TokenPoll::Pending) => {}
            Ok(TokenPoll::Token(token)) => match api::fetch_account_status(&agent, &token) {
                Ok(account) => {
                    let _ = store.save(&StoredYmSession {
                        token,
                        uid: Some(account.uid),
                        login: Some(account.login.clone()),
                        display_name: Some(account.display_name.clone()),
                        has_plus: account.has_plus,
                    });
                    let _ = res_tx.send(YmResponse::SignedIn { account });
                    return;
                }
                Err(message) => {
                    let _ = res_tx.send(YmResponse::AuthError { message });
                    return;
                }
            },
            Err(message) => {
                let _ = res_tx.send(YmResponse::AuthError { message });
                return;
            }
        }
    }
    if !cancel.load(Ordering::Relaxed) {
        let _ = res_tx.send(YmResponse::AuthError {
            message: "Код входа истёк. Нажми L, чтобы запросить новый".into(),
        });
    }
}
