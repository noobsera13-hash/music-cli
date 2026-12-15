use super::api::{ResolvedVkAudio, VkClient};
use super::model::{VkPlaylist, VkTrackItem, VkUser};
use super::secrets::{StoredVkSession, VkSecretStore};
use crate::core::types::RequestId;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::path::PathBuf;

pub enum VkRequest {
    LoadSession,
    LoginToken(String),
    Logout,
    MyAudio {
        req_id: RequestId,
    },
    Playlists {
        req_id: RequestId,
    },
    PlaylistTracks {
        req_id: RequestId,
        playlist: VkPlaylist,
    },
    Recommendations {
        req_id: RequestId,
    },
    Search {
        req_id: RequestId,
        query: String,
    },
    ResolveAudio {
        req_id: RequestId,
        track: VkTrackItem,
    },
    AddAudio {
        track: VkTrackItem,
    },
}

pub enum VkResponse {
    SessionLoaded(Option<VkUser>),
    LoginResult(Result<VkUser, String>),
    LoggedOut,
    MyAudio {
        req_id: RequestId,
        result: Result<Vec<VkTrackItem>, String>,
    },
    Playlists {
        req_id: RequestId,
        result: Result<Vec<VkPlaylist>, String>,
    },
    PlaylistTracks {
        req_id: RequestId,
        title: String,
        result: Result<Vec<VkTrackItem>, String>,
    },
    Recommendations {
        req_id: RequestId,
        result: Result<Vec<VkTrackItem>, String>,
    },
    Search {
        req_id: RequestId,
        result: Result<Vec<VkTrackItem>, String>,
    },
    AudioResolved {
        req_id: RequestId,
        track: VkTrackItem,
        result: Result<ResolvedVkAudio, String>,
    },
    AudioAdded(Result<String, String>),
}

pub fn spawn_vk_worker(data_dir: PathBuf) -> (Sender<VkRequest>, Receiver<VkResponse>) {
    let (req_tx, req_rx) = bounded::<VkRequest>(32);
    let (res_tx, res_rx) = bounded::<VkResponse>(32);
    std::thread::Builder::new()
        .name("vk-worker".into())
        .spawn(move || {
            let store = VkSecretStore::new(&data_dir);
            let client = VkClient::new();
            let mut session: Option<StoredVkSession> = None;

            for req in req_rx {
                match req {
                    VkRequest::LoadSession => {
                        session = store.load().ok().flatten();
                        let user = session.as_ref().map(|s| VkUser {
                            uid: s.uid,
                            display_name: s.display_name.clone(),
                        });
                        let _ = res_tx.send(VkResponse::SessionLoaded(user));
                    }
                    VkRequest::LoginToken(raw) => {
                        let res = client.verify_token(&raw).and_then(|(token, user)| {
                            let stored = StoredVkSession {
                                token,
                                uid: user.uid,
                                display_name: user.display_name.clone(),
                            };
                            store
                                .save(&stored)
                                .map_err(|e| format!("Не удалось сохранить сессию VK: {e}"))?;
                            session = Some(stored);
                            Ok(user)
                        });
                        let _ = res_tx.send(VkResponse::LoginResult(res));
                    }
                    VkRequest::Logout => {
                        session = None;
                        let _ = store.clear();
                        let _ = res_tx.send(VkResponse::LoggedOut);
                    }
                    VkRequest::MyAudio { req_id } => {
                        let result = match session.as_ref() {
                            Some(s) => client.my_audio(&s.token, s.uid),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::MyAudio { req_id, result });
                    }
                    VkRequest::Playlists { req_id } => {
                        let result = match session.as_ref() {
                            Some(s) => client.playlists(&s.token, s.uid),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::Playlists { req_id, result });
                    }
                    VkRequest::PlaylistTracks { req_id, playlist } => {
                        let title = playlist.title.clone();
                        let result = match session.as_ref() {
                            Some(s) => client.playlist_tracks(&s.token, &playlist),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::PlaylistTracks {
                            req_id,
                            title,
                            result,
                        });
                    }
                    VkRequest::Recommendations { req_id } => {
                        let result = match session.as_ref() {
                            Some(s) => client.recommendations(&s.token),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::Recommendations { req_id, result });
                    }
                    VkRequest::Search { req_id, query } => {
                        let result = match session.as_ref() {
                            Some(s) => client.search(&s.token, &query),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::Search { req_id, result });
                    }
                    VkRequest::ResolveAudio { req_id, track } => {
                        let result = match session.as_ref() {
                            Some(s) => client.resolve_audio(&s.token, &track),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::AudioResolved {
                            req_id,
                            track,
                            result,
                        });
                    }
                    VkRequest::AddAudio { track } => {
                        let result = match session.as_ref() {
                            Some(s) => client.add_audio(&s.token, &track).map(|()| {
                                format!("Добавлено в VK: {} — {}", track.artist, track.title)
                            }),
                            None => Err("Войди в VK (L)".into()),
                        };
                        let _ = res_tx.send(VkResponse::AudioAdded(result));
                    }
                }
            }
        })
        .ok();
    (req_tx, res_rx)
}
