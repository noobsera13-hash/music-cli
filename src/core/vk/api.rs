//! VK Music API client (adapted from Prime CD's proven Kate Mobile protocol).
//! Only the access token is kept (encrypted in `VkSecretStore`), never passwords.

use super::model::{VkPlaylist, VkTrackItem, VkUser};
use crate::core::diagnostics::redact;
use crate::core::library::sanitize_text;
use serde_json::Value;
use std::time::Duration;
use url::Url;

pub const API_VERSION: &str = "5.131";
pub const USER_AGENT: &str = "KateMobileAndroid/56 lite-460 (Android 4.4.2; SDK 19; x86; unknown Android SDK built for x86; en)";
pub const OAUTH_SIGN_IN_URL: &str = "https://oauth.vk.com/authorize?client_id=2685278&display=mobile&redirect_uri=https://oauth.vk.com/blank.html&scope=audio,offline&response_type=token&v=5.131";

#[derive(Debug, Clone)]
pub struct ResolvedVkAudio {
    pub url: String,
    pub ext: String,
    pub headers: Vec<(String, String)>,
}

pub struct VkClient {
    agent: ureq::Agent,
}

impl VkClient {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .middleware(crate::core::proxy::route)
            .timeout_global(Some(Duration::from_secs(12)))
            .user_agent(USER_AGENT)
            .build()
            .new_agent();
        Self { agent }
    }

    fn call(&self, token: &str, method: &str, params: &[(&str, &str)]) -> Result<Value, String> {
        let mut form: Vec<(&str, &str)> = Vec::with_capacity(params.len() + 3);
        form.push(("v", API_VERSION));
        form.push(("access_token", token));
        form.push(("lang", "ru"));
        form.extend_from_slice(params);

        let url = format!("https://api.vk.com/method/{method}");
        let mut response = self
            .agent
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .send_form(form)
            .map_err(|error| format!("VK сеть: {}", redact(&error.to_string())))?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|_| "VK: ошибка чтения ответа".to_string())?;
        parse_vk_envelope(&text)
    }

    pub fn verify_token(&self, raw_input: &str) -> Result<(String, VkUser), String> {
        let token = extract_token_from_input(raw_input).ok_or_else(|| {
            "Вставь токен VK или URL после входа (blank.html#access_token=...)".to_string()
        })?;
        let value = self.call(&token, "users.get", &[])?;
        let user = parse_user(&value)?;
        Ok((token, user))
    }

    pub fn my_audio(&self, token: &str, uid: i64) -> Result<Vec<VkTrackItem>, String> {
        let uid_str = uid.to_string();
        let value = self.call(
            token,
            "audio.get",
            &[("owner_id", &uid_str), ("count", "150")],
        )?;
        Ok(parse_track_list(&value))
    }

    pub fn search(&self, token: &str, query: &str) -> Result<Vec<VkTrackItem>, String> {
        let value = self.call(
            token,
            "audio.search",
            &[("q", query), ("count", "100"), ("auto_complete", "1")],
        )?;
        Ok(parse_track_list(&value))
    }

    pub fn recommendations(&self, token: &str) -> Result<Vec<VkTrackItem>, String> {
        let mut tracks = self
            .call(
                token,
                "audio.getRecommendations",
                &[("count", "60"), ("shuffle", "1")],
            )
            .map(|v| parse_track_list(&v))
            .unwrap_or_default();
        if tracks.is_empty() {
            let popular = self.call(
                token,
                "audio.getPopular",
                &[("count", "60"), ("only_eng", "0")],
            )?;
            tracks = parse_track_list(&popular);
        }
        Ok(tracks)
    }

    pub fn playlists(&self, token: &str, uid: i64) -> Result<Vec<VkPlaylist>, String> {
        let uid_str = uid.to_string();
        let value = self.call(
            token,
            "audio.getPlaylists",
            &[("owner_id", &uid_str), ("count", "100")],
        )?;
        Ok(parse_playlists(&value))
    }

    pub fn playlist_tracks(
        &self,
        token: &str,
        playlist: &VkPlaylist,
    ) -> Result<Vec<VkTrackItem>, String> {
        let owner_id = playlist.owner_id.to_string();
        let pid = playlist.playlist_id.to_string();
        let mut params = vec![
            ("owner_id", owner_id.as_str()),
            ("album_id", pid.as_str()),
            ("playlist_id", pid.as_str()),
            ("count", "150"),
        ];
        if let Some(key) = playlist.access_key.as_deref() {
            params.push(("access_key", key));
        }
        let value = self.call(token, "audio.get", &params)?;
        Ok(parse_track_list(&value))
    }

    pub fn add_audio(&self, token: &str, track: &VkTrackItem) -> Result<(), String> {
        let owner_id = track.owner_id.to_string();
        let audio_id = track.audio_id.to_string();
        self.call(
            token,
            "audio.add",
            &[("owner_id", &owner_id), ("audio_id", &audio_id)],
        )?;
        Ok(())
    }

    pub fn resolve_audio(
        &self,
        token: &str,
        track: &VkTrackItem,
    ) -> Result<ResolvedVkAudio, String> {
        let key = track.audio_key();
        let fresh_url = self
            .call(token, "audio.getById", &[("audios", &key)])
            .ok()
            .and_then(|v| {
                v["response"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|item| item["url"].as_str())
                    .map(str::to_owned)
            })
            .filter(|u| !u.trim().is_empty())
            .or_else(|| track.stream_url.clone().filter(|u| !u.trim().is_empty()))
            .ok_or_else(|| {
                "VK не отдаёт аудиопоток для этого трека (ограничение правообладателя или региона)"
                    .to_string()
            })?;

        let parsed =
            Url::parse(&fresh_url).map_err(|_| "VK вернул некорректный URL потока".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("VK вернул неподдерживаемую схему URL".into());
        }

        let headers = vec![("User-Agent".to_string(), USER_AGENT.to_string())];
        if fresh_url.contains(".m3u8") {
            return resolve_hls_stream(&self.agent, &fresh_url, headers);
        }
        let ext = if fresh_url.contains(".m4a") || fresh_url.contains(".mp4") {
            "m4a"
        } else {
            "mp3"
        };
        Ok(ResolvedVkAudio {
            url: fresh_url,
            ext: ext.into(),
            headers,
        })
    }
}

/// Convert VK HLS index.m3u8 URL to direct MP3 when VK uses its standard `/index.m3u8` pattern,
/// otherwise pass the resolved URL for playback.
fn resolve_hls_stream(
    agent: &ureq::Agent,
    m3u8_url: &str,
    headers: Vec<(String, String)>,
) -> Result<ResolvedVkAudio, String> {
    // VK audio HLS URLs frequently follow `.../<hash>/<id>/index.m3u8?extra=...` where
    // stripping `/index.m3u8` to `.mp3` yields the direct MP3 stream. Probe with HEAD first.
    if let Some(mp3_candidate) = m3u8_to_mp3_candidate(m3u8_url) {
        if let Ok(resp) = agent
            .head(&mp3_candidate)
            .header("User-Agent", USER_AGENT)
            .call()
        {
            if resp.status().is_success() {
                return Ok(ResolvedVkAudio {
                    url: mp3_candidate,
                    ext: "mp3".into(),
                    headers,
                });
            }
        }
    }
    Err(
        "Этот трек VK отдаётся только как зашифрованный HLS (.m3u8); прямая дорожка недоступна"
            .into(),
    )
}

pub fn m3u8_to_mp3_candidate(url: &str) -> Option<String> {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    let stripped = base.strip_suffix("/index.m3u8")?;
    let mut parts: Vec<&str> = stripped.split('/').collect();
    if parts.len() >= 2 && parts[parts.len() - 2].len() >= 8 {
        // Remove the extra HLS path hash segment before track id when present.
        let id = parts.pop()?;
        let _hash = parts.pop()?;
        let mp3 = format!("{}/{id}.mp3", parts.join("/"));
        return Some(match query {
            Some(q) => format!("{mp3}?{q}"),
            None => mp3,
        });
    }
    let mp3 = format!("{stripped}.mp3");
    Some(match query {
        Some(q) => format!("{mp3}?{q}"),
        None => mp3,
    })
}

pub fn extract_token_from_input(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(after) = trimmed.split("access_token=").nth(1) {
        let token = after.split('&').next().unwrap_or(after).trim();
        if !token.is_empty() {
            return Some(token.to_owned());
        }
    }
    if !trimmed.contains(char::is_whitespace) && trimmed.len() >= 16 {
        return Some(trimmed.to_owned());
    }
    None
}

pub fn parse_vk_envelope(text: &str) -> Result<Value, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| "VK вернул некорректный JSON".to_string())?;
    if let Some(err) = value.get("error") {
        let code = err["error_code"].as_i64().unwrap_or_default();
        let msg = err["error_msg"].as_str().unwrap_or("Неизвестная ошибка");
        return match code {
            5 => Err("Сессия VK истекла — войди снова (L)".into()),
            201 | 203 => Err("VK закрыл доступ к этой музыке".into()),
            14 => Err("VK запросил капчу — попробуй повторить позже".into()),
            _ => Err(format!("VK ({code}): {}", sanitize_text(msg))),
        };
    }
    Ok(value)
}

pub fn parse_user(value: &Value) -> Result<VkUser, String> {
    let user = value["response"]
        .as_array()
        .and_then(|arr| arr.first())
        .ok_or_else(|| "VK не вернул профиль пользователя".to_string())?;
    let uid = user["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| "VK не вернул ID пользователя".to_string())?;
    let first = user["first_name"].as_str().unwrap_or_default();
    let last = user["last_name"].as_str().unwrap_or_default();
    let name = sanitize_text(&format!("{first} {last}"));
    Ok(VkUser {
        uid,
        display_name: if name.is_empty() {
            format!("id{uid}")
        } else {
            name
        },
    })
}

pub fn parse_track_list(value: &Value) -> Vec<VkTrackItem> {
    let items = value
        .pointer("/response/items")
        .and_then(Value::as_array)
        .or_else(|| value["response"].as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    items.iter().filter_map(parse_track).collect()
}

pub fn parse_track(item: &Value) -> Option<VkTrackItem> {
    let owner_id = item["owner_id"].as_i64().filter(|v| *v != 0)?;
    let audio_id = item["id"].as_i64().filter(|v| *v != 0)?;
    let stream_url = item["url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let restricted = item["content_restricted"].as_i64().unwrap_or(0) != 0;
    let unavailable = restricted && stream_url.is_none();

    let base_title = sanitize_text(item["title"].as_str().unwrap_or_default());
    let subtitle = sanitize_text(item["subtitle"].as_str().unwrap_or_default());
    let title = if subtitle.is_empty() {
        base_title
    } else {
        format!("{base_title} ({subtitle})")
    };
    let artist = sanitize_text(item["artist"].as_str().unwrap_or_default());
    let access_key = item["access_key"]
        .as_str()
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
        })
        .filter(|s| !s.is_empty());
    let duration_ms = item["duration"]
        .as_u64()
        .filter(|d| *d > 0)
        .map(|d| d.saturating_mul(1000));
    let cover_url = item
        .pointer("/album/thumb/photo_600")
        .or_else(|| item.pointer("/album/thumb/photo_300"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);

    Some(VkTrackItem {
        owner_id,
        audio_id,
        access_key,
        title: if title.is_empty() {
            "Без названия".into()
        } else {
            title
        },
        artist: if artist.is_empty() {
            "Неизвестный исполнитель".into()
        } else {
            artist
        },
        duration_ms,
        cover_url,
        stream_url,
        unavailable,
    })
}

pub fn parse_playlists(value: &Value) -> Vec<VkPlaylist> {
    let Some(items) = value.pointer("/response/items").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let owner_id = item["owner_id"].as_i64()?;
            let playlist_id = item["id"].as_i64()?;
            let title = sanitize_text(item["title"].as_str().unwrap_or_default());
            Some(VkPlaylist {
                owner_id,
                playlist_id,
                access_key: item["access_key"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                title: if title.is_empty() {
                    "Плейлист VK".into()
                } else {
                    title
                },
                track_count: item["count"].as_u64().unwrap_or(0) as usize,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_token_extraction_handles_raw_and_oauth_redirect_url() {
        assert_eq!(
            extract_token_from_input(
                "https://oauth.vk.com/blank.html#access_token=vk1.a.abcdef1234567890&expires_in=0&user_id=42"
            ),
            Some("vk1.a.abcdef1234567890".into())
        );
        assert_eq!(
            extract_token_from_input("vk1.a.direct_token_value_12345"),
            Some("vk1.a.direct_token_value_12345".into())
        );
        assert_eq!(extract_token_from_input("too short"), None);
    }

    #[test]
    fn vk_parsers_handle_tracks_restricted_items_playlists_and_errors() {
        let payload = r#"{
            "response": {
                "count": 2,
                "items": [
                    {
                        "owner_id": -2000123,
                        "id": 456789,
                        "access_key": "abc123",
                        "title": "Спокойная ночь",
                        "subtitle": "Remaster",
                        "artist": "Кино",
                        "duration": 367,
                        "url": "https://cs1.vkuseraudio.net/p1/test.mp3",
                        "album": {"thumb": {"photo_600": "https://img.example/600.jpg"}}
                    },
                    {
                        "owner_id": 100,
                        "id": 200,
                        "title": "Blocked Song",
                        "artist": "Label",
                        "duration": 180,
                        "content_restricted": 1,
                        "url": ""
                    }
                ]
            }
        }"#;
        let envelope = parse_vk_envelope(payload).unwrap();
        let tracks = parse_track_list(&envelope);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].title, "Спокойная ночь (Remaster)");
        assert_eq!(tracks[0].artist, "Кино");
        assert_eq!(tracks[0].duration_ms, Some(367_000));
        assert_eq!(tracks[0].audio_key(), "-2000123_456789_abc123");
        assert!(!tracks[0].unavailable);
        assert!(tracks[1].unavailable);

        let err = parse_vk_envelope(r#"{"error":{"error_code":5,"error_msg":"User auth failed"}}"#)
            .unwrap_err();
        assert!(err.contains("истекла"));

        let pl = parse_vk_envelope(
            r#"{"response":{"items":[{"owner_id":42,"id":7,"access_key":"xyz","title":"Ночной","count":18}]}}"#,
        )
        .unwrap();
        let playlists = parse_playlists(&pl);
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].title, "Ночной");
        assert_eq!(playlists[0].track_count, 18);
    }

    #[test]
    fn vk_m3u8_to_mp3_candidate_rewrites_standard_vk_hls_paths() {
        assert_eq!(
            m3u8_to_mp3_candidate(
                "https://cs9.vkuseraudio.net/s/v1/ac/abcdef123456/track999/index.m3u8?siren=1"
            ),
            Some("https://cs9.vkuseraudio.net/s/v1/ac/track999.mp3?siren=1".into())
        );
    }
}
