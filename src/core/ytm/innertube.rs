use super::cookies::{CookieJar, ORIGIN, unix_time};
use super::data_api::{ApiError, decode};
use super::model::{BrowseTarget, Continuation, Mutation, Occurrence, YtmPage, YtmShelfStatus};
use serde_json::{Value, json};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_RESPONSE: u64 = 8 * 1024 * 1024;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .user_agent("Mozilla/5.0")
        .build()
        .new_agent()
}

pub struct MusicApi<'a> {
    agent: &'a ureq::Agent,
    cookies: Option<&'a CookieJar>,
    cancelled: &'a AtomicBool,
    base: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MusicAccount {
    pub name: String,
    channel_id: Option<String>,
}

impl MusicAccount {
    pub fn same_channel(&self, other: &Self) -> bool {
        self.channel_id.is_some() && self.channel_id == other.channel_id
    }

    pub fn same_name_without_channel_id(&self, other: &Self) -> bool {
        (self.channel_id.is_none() || other.channel_id.is_none()) && self.name == other.name
    }
}

impl<'a> MusicApi<'a> {
    pub fn new(
        agent: &'a ureq::Agent,
        cookies: Option<&'a CookieJar>,
        cancelled: &'a AtomicBool,
    ) -> Self {
        Self {
            agent,
            cookies,
            cancelled,
            base: ORIGIN,
        }
    }

    #[cfg(test)]
    pub(crate) fn at(mut self, base: &'a str) -> Self {
        self.base = base;
        self
    }

    pub fn page(
        &self,
        target: &BrowseTarget,
        token: Option<&Continuation>,
    ) -> Result<YtmPage, YtmShelfStatus> {
        let (endpoint, mut payload) = match target {
            BrowseTarget::Home => ("browse", json!({"browseId": "FEmusic_home"})),
            BrowseTarget::Explore => ("browse", json!({"browseId": "FEmusic_explore"})),
            BrowseTarget::Browse { id, params } => {
                let mut payload = json!({"browseId": id});
                if let Some(params) = params {
                    payload["params"] = json!(params);
                }
                ("browse", payload)
            }
            BrowseTarget::Playlist(id) => ("browse", json!({"browseId": format!("VL{id}")})),
            BrowseTarget::Search(query) => ("search", json!({"query": query})),
            BrowseTarget::Video(id) => {
                return Ok(YtmPage {
                    title: "Прямая ссылка".into(),
                    shelves: vec![super::model::YtmShelf {
                        title: "Видео".into(),
                        items: vec![super::model::track(
                            id,
                            format!("YouTube · {id}"),
                            "YouTube Music".into(),
                            None,
                            None,
                            None,
                        )],
                        continuation: None,
                    }],
                    ..YtmPage::default()
                });
            }
            BrowseTarget::Watch {
                video_id,
                playlist_id,
                params,
            } => {
                let mut payload = json!({"videoId": video_id, "isAudioOnly": true,
                "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"});
                if let Some(id) = playlist_id {
                    payload["playlistId"] = json!(id);
                }
                if let Some(params) = params {
                    payload["params"] = json!(params);
                }
                ("next", payload)
            }
            BrowseTarget::Library if self.cookies.is_some() => {
                ("browse", json!({"browseId": "FEmusic_liked_playlists"}))
            }
            BrowseTarget::Likes if self.cookies.is_some() => {
                ("browse", json!({"browseId": "VLLM"}))
            }
            BrowseTarget::Wave if self.cookies.is_some() => (
                "next",
                json!({"playlistId": "RDTMAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY",
                "isAudioOnly": true, "enablePersistentPlaylistPanel": true,
                "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"}),
            ),
            _ => return Err(YtmShelfStatus::AccessDenied),
        };
        if token.is_some() {
            payload = json!({});
        }
        let root = self
            .call(endpoint, payload, token, true)
            .map_err(ApiError::status)?;
        let mut page = super::parse::page(endpoint, &root)?;
        if *target == BrowseTarget::Library {
            page.title = "Плейлисты YouTube Music".into();
        } else if *target == BrowseTarget::Likes {
            page.title = "Понравившаяся музыка YouTube Music".into();
        }
        Ok(page)
    }

    fn call(
        &self,
        endpoint: &str,
        mut payload: Value,
        token: Option<&Continuation>,
        select_account: bool,
    ) -> Result<Value, ApiError> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(ApiError::Cancelled);
        }
        let version = "1.20261125.01.00";
        payload["context"] = json!({"client": {"clientName": "WEB_REMIX",
            "clientVersion": version, "hl": "en"}});
        let path = format!("/youtubei/v1/{endpoint}");
        let url = format!("{}{path}?prettyPrint=false", self.base);
        let mut request = self
            .agent
            .post(&url)
            .header("Origin", ORIGIN)
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", version);
        if let Some(cookies) = self.cookies {
            let (cookie, authorization, auth_user) =
                cookies.headers(&path, unix_time()).ok_or_else(|| {
                    if cookies.current() {
                        ApiError::Http(401)
                    } else {
                        ApiError::CookiesExpired
                    }
                })?;
            request = request
                .header("Cookie", cookie)
                .header("Authorization", authorization)
                .header("X-Origin", ORIGIN);
            if select_account {
                request = request.header("X-Goog-AuthUser", auth_user);
            }
        }
        if let Some(token) = token {
            request = request
                .query("continuation", &token.0)
                .query("ctoken", &token.0);
        }
        let reply = decode(request.send_json(payload));
        if self.cookies.is_none() {
            return reply;
        }
        match reply {
            Err(ApiError::Http(401)) => Err(ApiError::CookiesExpired),
            Ok(root)
                if root
                    .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                    .and_then(Value::as_bool)
                    == Some(true)
                    || root
                        .pointer("/playabilityStatus/status")
                        .and_then(Value::as_str)
                        == Some("LOGIN_REQUIRED") =>
            {
                Err(ApiError::CookiesExpired)
            }
            other => other,
        }
    }

    pub fn account(&self, select_account: bool) -> Result<MusicAccount, ApiError> {
        fn find(node: &Value) -> Option<MusicAccount> {
            if let Some(header) = node.get("activeAccountHeaderRenderer") {
                let name = &header["accountName"];
                let name = name["simpleText"]
                    .as_str()
                    .or_else(|| name["runs"][0]["text"].as_str())
                    .filter(|name| !name.trim().is_empty())
                    .map(str::to_owned)?;
                let channel_id = header["channelId"]
                    .as_str()
                    .or_else(|| {
                        header
                            .pointer("/navigationEndpoint/browseEndpoint/browseId")?
                            .as_str()
                    })
                    .filter(|id| id.starts_with("UC"))
                    .map(str::to_owned);
                return Some(MusicAccount { name, channel_id });
            }
            if let Some(array) = node.as_array() {
                array.iter().find_map(find)
            } else {
                node.as_object()?.values().find_map(find)
            }
        }
        if self.cookies.is_none() {
            return Err(ApiError::Denied);
        }
        let root = self.call("account/account_menu", json!({}), None, select_account)?;
        find(&root).ok_or(ApiError::Invalid)
    }

    pub fn mutate(&self, action: &Mutation) -> Result<(), ApiError> {
        if self.cookies.is_none() {
            return Err(ApiError::Denied);
        }
        let (endpoint, payload) = match action {
            Mutation::Create(title) => (
                "playlist/create",
                json!({
                    "title": title, "description": "", "privacyStatus": "PRIVATE"
                }),
            ),
            Mutation::Add {
                playlist: BrowseTarget::Playlist(id),
                video_id,
            } => (
                "browse/edit_playlist",
                json!({"playlistId": id, "actions": [{
                    "action": "ACTION_ADD_VIDEO", "addedVideoId": video_id, "dedupeOption": "DEDUPE_OPTION_SKIP"
                }]}),
            ),
            Mutation::Remove {
                playlist: BrowseTarget::Playlist(id),
                video_id,
                occurrence: Occurrence::Music(occurrence),
            } => (
                "browse/edit_playlist",
                json!({"playlistId": id, "actions": [{
                    "action": "ACTION_REMOVE_VIDEO", "removedVideoId": video_id, "setVideoId": occurrence
                }]}),
            ),
            Mutation::Rate { video_id, liked } => (
                if *liked {
                    "like/like"
                } else {
                    "like/removelike"
                },
                json!({"target": {"videoId": video_id}}),
            ),
            _ => return Err(ApiError::Denied),
        };
        let response = self.call(endpoint, payload, None, true)?;
        if response.get("error").is_some() || response["status"] == "STATUS_FAILED" {
            return Err(ApiError::Denied);
        }
        if (endpoint == "playlist/create" && response["playlistId"].is_string())
            || response["status"] == "STATUS_SUCCEEDED"
            || (endpoint.starts_with("like/")
                && (response.is_null()
                    || response.get("actions").is_some()
                    || response.get("responseContext").is_some()))
        {
            Ok(())
        } else {
            Err(ApiError::Uncertain)
        }
    }
}

const PLAYER_VERSION: &str = "1.65.10";
pub const PLAYER_USER_AGENT: &str = "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";

pub fn player_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .middleware(crate::core::proxy::route)
        .timeout_global(Some(Duration::from_secs(4)))
        .user_agent(PLAYER_USER_AGENT)
        .build()
        .new_agent()
}

pub struct DirectAudio<'a> {
    pub url: &'a str,
    pub ext: &'static str,
    pub duration_ms: u64,
}

pub fn fetch_player(agent: &ureq::Agent, video_id: &str) -> Option<Value> {
    let payload = json!({"videoId": video_id, "context": {"client": {
        "clientName": "ANDROID_VR", "clientVersion": PLAYER_VERSION,
        "deviceMake": "Oculus", "deviceModel": "Quest 3", "androidSdkVersion": 32,
        "osName": "Android", "osVersion": "12L", "hl": "en"
    }}});
    let mut response = agent
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("X-YouTube-Client-Name", "28")
        .header("X-YouTube-Client-Version", PLAYER_VERSION)
        .send_json(payload)
        .ok()?;
    serde_json::from_reader(response.body_mut().as_reader().take(MAX_RESPONSE)).ok()
}

pub fn direct_audio(root: &Value) -> Option<DirectAudio<'_>> {
    if root
        .pointer("/playabilityStatus/status")
        .and_then(Value::as_str)
        != Some("OK")
    {
        return None;
    }
    let positive = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|n| *n > 0)
    };
    root.pointer("/streamingData/adaptiveFormats")?
        .as_array()?
        .iter()
        .filter_map(|format| {
            let mime = format["mimeType"].as_str()?;
            let ext = if mime.starts_with("audio/webm;") && mime.contains("opus") {
                "webm"
            } else if mime.starts_with("audio/mp4;") && mime.contains("mp4a") {
                "m4a"
            } else {
                return None;
            };
            let url = format["url"].as_str()?;
            let parsed = url::Url::parse(url).ok()?;
            if parsed.scheme() != "https" || parsed.host_str().is_none() {
                return None;
            }
            positive(&format["contentLength"])?;
            let duration_ms = positive(&format["approxDurationMs"])?;
            let bitrate = positive(&format["bitrate"])?;
            Some((
                bitrate,
                ext == "webm",
                DirectAudio {
                    url,
                    ext,
                    duration_ms,
                },
            ))
        })
        .max_by_key(|(bitrate, webm, _)| (*bitrate, *webm))
        .map(|(_, _, audio)| audio)
}

#[cfg(test)]
mod tests {

    #[test]
    fn search_preserves_empty_schema_http_and_network_failures() {
        use crate::core::ytm::test_http::server;
        let (base, worker) = server(7, |index, _| match index {
            0 => (
                200,
                json!({"contents": {"musicShelfRenderer": {"contents": []}}}),
            ),
            1 => (200, json!({"different": []})),
            2 => (401, json!({})),
            3 => (403, json!({})),
            4 => (429, json!({})),
            5 => (200, json!({"error": {"code": 429}})),
            6 => (401, json!({})),
            _ => unreachable!(),
        });
        let agent = agent();
        let cancel = AtomicBool::new(false);
        let jar = CookieJar::fixture();
        let guest = MusicApi::new(&agent, None, &cancel).at(&base);
        let search = BrowseTarget::Search("fixture".into());
        for expected in [
            YtmShelfStatus::Empty,
            YtmShelfStatus::ChangedSchema,
            YtmShelfStatus::Unauthorized,
            YtmShelfStatus::Forbidden,
            YtmShelfStatus::RateLimited,
            YtmShelfStatus::RateLimited,
        ] {
            assert_eq!(guest.page(&search, None).unwrap_err(), expected);
        }
        let signed_in = MusicApi::new(&agent, Some(&jar), &cancel).at(&base);
        assert_eq!(
            signed_in.page(&search, None).unwrap_err(),
            YtmShelfStatus::CookiesExpired
        );
        worker.join().unwrap();

        let timeout_agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(100)))
            .build()
            .new_agent();
        let slow = crate::core::stream::http_source::tests::Server::start(|_| {
            std::thread::sleep(Duration::from_millis(200));
            Vec::new()
        });
        let music = MusicApi::new(&timeout_agent, None, &cancel).at(&slow.url);
        assert_eq!(
            music.page(&search, None).unwrap_err(),
            YtmShelfStatus::Network
        );
    }

    #[test]
    fn mixed_search_sends_partial_query_without_type_filter() {
        use crate::core::ytm::test_http::server;

        let (base, worker) = server(1, |_, request| {
            assert_eq!(request.method, "POST");
            assert_eq!(
                request.target.split('?').next(),
                Some("/youtubei/v1/search")
            );
            let body = request.json();
            assert_eq!(body["query"], "night dr");
            assert!(body.get("params").is_none());
            (
                200,
                serde_json::from_str(include_str!(
                    "../../../tests/fixtures/ytm/search_top_result.json"
                ))
                .unwrap(),
            )
        });
        let agent = agent();
        let cancel = AtomicBool::new(false);
        let music = MusicApi {
            agent: &agent,
            cookies: None,
            cancelled: &cancel,
            base: &base,
        };
        let results = music
            .page(&BrowseTarget::Search("night dr".into()), None)
            .unwrap();
        assert_eq!(results.shelves[0].items[0].title(), "Night Drive");
        assert_eq!(results.shelves[1].items[0].title(), "Night Album");
        worker.join().unwrap();
    }

    #[test]
    fn signed_music_session_mutates_exact_entries_and_continues_the_personal_mix() {
        use crate::core::ytm::model::YtmItem;
        use crate::core::ytm::test_http::server;

        let (base, worker) = server(8, |index, request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.header("Cookie"), Some("SAPISID=fixture"));
            assert!(
                request
                    .header("Authorization")
                    .unwrap()
                    .starts_with("SAPISIDHASH ")
            );
            assert_eq!(request.header("X-Goog-AuthUser"), Some("2"));
            let body = request.json();
            assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
            let endpoint = request.target.split('?').next().unwrap();
            match index {
                0 => {
                    assert_eq!(endpoint, "/youtubei/v1/account/account_menu");
                    (
                        200,
                        json!({"actions": [{"activeAccountHeaderRenderer": {
                            "accountName": {"runs": [{"text": "Fixture Music account"}]}
                        }}]}),
                    )
                }
                1 => {
                    assert_eq!(endpoint, "/youtubei/v1/playlist/create");
                    assert_eq!(body["privacyStatus"], "PRIVATE");
                    (200, json!({"playlistId": "PLanon"}))
                }
                2 => {
                    assert_eq!(endpoint, "/youtubei/v1/browse/edit_playlist");
                    assert_eq!(body["actions"][0]["addedVideoId"], "SampleID001");
                    (200, json!({"status": "STATUS_SUCCEEDED"}))
                }
                3 => {
                    assert_eq!(endpoint, "/youtubei/v1/browse/edit_playlist");
                    assert_eq!(body["actions"].as_array().unwrap().len(), 1);
                    assert_eq!(body["actions"][0]["removedVideoId"], "SampleID001");
                    assert_eq!(body["actions"][0]["setVideoId"], "occurrence_b");
                    (200, json!({"status": "STATUS_SUCCEEDED"}))
                }
                4 | 5 => {
                    assert_eq!(
                        endpoint,
                        if index == 4 {
                            "/youtubei/v1/like/like"
                        } else {
                            "/youtubei/v1/like/removelike"
                        }
                    );
                    assert_eq!(body["target"]["videoId"], "SampleID001");
                    (200, json!({"responseContext": {}}))
                }
                6 => {
                    assert_eq!(endpoint, "/youtubei/v1/next");
                    assert!(body["playlistId"].as_str().unwrap().starts_with("RDTMAK5"));
                    (
                        200,
                        json!({"contents": {"playlistPanelRenderer": {
                            "contents": [{"playlistPanelVideoRenderer": {"title": {"simpleText": "First"}, "videoId": "SampleID001"}}],
                            "continuations": [{"nextRadioContinuationData": {"continuation": "fixture-wave"}}]
                        }}}),
                    )
                }
                7 => {
                    assert_eq!(endpoint, "/youtubei/v1/next");
                    assert_eq!(request.params()["continuation"], "fixture-wave");
                    (
                        200,
                        json!({"continuationContents": {"playlistPanelContinuation": {
                            "contents": [{"playlistPanelVideoRenderer": {"title": {"simpleText": "Second"}, "videoId": "SampleID002"}}]
                        }}}),
                    )
                }
                _ => unreachable!(),
            }
        });
        let agent = agent();
        let jar = CookieJar::fixture();
        let cancel = AtomicBool::new(false);
        let music = MusicApi {
            agent: &agent,
            cookies: Some(&jar),
            cancelled: &cancel,
            base: &base,
        };
        assert_eq!(music.account(true).unwrap().name, "Fixture Music account");
        music
            .mutate(&Mutation::Create("Fixture title".into()))
            .unwrap();
        let playlist = BrowseTarget::Playlist("PLanon".into());
        music
            .mutate(&Mutation::Add {
                playlist: playlist.clone(),
                video_id: "SampleID001".into(),
            })
            .unwrap();
        let fixture = include_str!("../../../tests/fixtures/ytm/playlist.json");
        let page =
            super::super::parse::page("browse", &serde_json::from_str(fixture).unwrap()).unwrap();
        let YtmItem::Track {
            occurrence: Some(occurrence),
            ..
        } = &page.shelves[0].items[1]
        else {
            panic!()
        };
        music
            .mutate(&Mutation::Remove {
                playlist,
                video_id: "SampleID001".into(),
                occurrence: occurrence.clone(),
            })
            .unwrap();
        for liked in [true, false] {
            music
                .mutate(&Mutation::Rate {
                    video_id: "SampleID001".into(),
                    liked,
                })
                .unwrap();
        }
        let first = music.page(&BrowseTarget::Wave, None).unwrap();
        let token = first.shelves[0].continuation.as_ref().unwrap();
        let next = music.page(&BrowseTarget::Wave, Some(token)).unwrap();
        assert_eq!(first.shelves[0].items[0].title(), "First");
        assert_eq!(next.shelves[0].items[0].title(), "Second");
        worker.join().unwrap();
    }

    use super::*;

    #[test]
    fn player_picks_best_playable_direct_audio() {
        let audio = |mime: &str, bitrate: u64, url: &str| {
            json!({
                "mimeType": mime, "bitrate": bitrate, "url": url,
                "contentLength": "4321000", "approxDurationMs": "123456"
            })
        };
        let opus = "audio/webm; codecs=\"opus\"";
        let aac = "audio/mp4; codecs=\"mp4a.40.2\"";
        let mut ciphered = audio(opus, 500, "");
        ciphered.as_object_mut().unwrap().remove("url");
        ciphered["signatureCipher"] = json!("s=cipher&url=https%3A...");
        let mut no_length = audio(opus, 400, "https://example.com/no-length");
        no_length["contentLength"] = json!("0");
        let mut root = json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {"adaptiveFormats": [
                ciphered, no_length,
                audio("video/mp4", 900, "https://example.com/video"),
                audio(aac, 160, "https://example.com/aac"),
                audio(opus, 160, "https://example.com/opus"),
                audio(opus, 120, "https://example.com/low"),
            ]}
        });
        let selected = direct_audio(&root).unwrap();
        assert_eq!(
            (selected.url, selected.ext, selected.duration_ms),
            ("https://example.com/opus", "webm", 123456)
        );
        root["streamingData"]["adaptiveFormats"][3]["bitrate"] = json!(192);
        assert_eq!(direct_audio(&root).unwrap().ext, "m4a");
        root["playabilityStatus"]["status"] = json!("LOGIN_REQUIRED");
        assert!(direct_audio(&root).is_none());
    }
}
