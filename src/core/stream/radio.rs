use crate::core::types::RadioStation;
use crossbeam_channel::{Receiver, bounded};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;
use url::Url;

const RADIO_SERVERS: &[&str] = &[
    "https://de1.api.radio-browser.info",
    "https://nl1.api.radio-browser.info",
    "https://at1.api.radio-browser.info",
];

#[derive(Deserialize)]
struct RawStation {
    stationuuid: Option<String>,
    name: Option<String>,
    url_resolved: Option<String>,
    url: Option<String>,
    countrycode: Option<String>,
    codec: Option<String>,
    bitrate: Option<u32>,
    tags: Option<String>,
    hls: Option<u8>,
}

/// Curated list of reliable, high-quality music stations (no bot-farmed spam).
pub fn curated_stations() -> Vec<RadioStation> {
    let entries: &[(&str, &str, &str, &str, u32, &str)] = &[
        (
            "Radio Paradise — Main Mix (FLAC)",
            "https://stream.radioparadise.com/flac",
            "US",
            "FLAC",
            900,
            "eclectic, rock, indie, lossless",
        ),
        (
            "Radio Paradise — Rock Mix (FLAC)",
            "https://stream.radioparadise.com/rock-flac",
            "US",
            "FLAC",
            900,
            "rock, alt, indie, lossless",
        ),
        (
            "Radio Paradise — Mellow Mix (FLAC)",
            "https://stream.radioparadise.com/mellow-flac",
            "US",
            "FLAC",
            900,
            "chill, mellow, acoustic, lossless",
        ),
        (
            "SomaFM — Groove Salad",
            "https://ice2.somafm.com/groovesalad-256-mp3",
            "US",
            "MP3",
            256,
            "ambient, downtempo, chill",
        ),
        (
            "SomaFM — DEF CON Radio",
            "https://ice2.somafm.com/defcon-256-mp3",
            "US",
            "MP3",
            256,
            "electronic, hacker, cyberpunk",
        ),
        (
            "SomaFM — Vaporwaves",
            "https://ice2.somafm.com/vaporwaves-128-mp3",
            "US",
            "MP3",
            128,
            "vaporwave, synth, retro",
        ),
        (
            "SomaFM — Space Station Soma",
            "https://ice2.somafm.com/spacestation-128-mp3",
            "US",
            "MP3",
            128,
            "ambient, space, electronic",
        ),
        (
            "SomaFM — Indie Pop Rocks!",
            "https://ice2.somafm.com/indiepop-128-mp3",
            "US",
            "MP3",
            128,
            "indie, pop, rock",
        ),
        (
            "Nightride FM — Synthwave",
            "https://stream.nightride.fm/nightride.mp3",
            "US",
            "MP3",
            320,
            "synthwave, retrowave, outrun",
        ),
        (
            "Nightride FM — Chillsynth",
            "https://stream.nightride.fm/chillsynth.mp3",
            "US",
            "MP3",
            320,
            "chillsynth, ambient, synthwave",
        ),
        (
            "Nightwave Plaza — Vaporwave",
            "https://radio.plaza.one/mp3",
            "US",
            "MP3",
            128,
            "vaporwave, future funk",
        ),
        (
            "Radio Record — Main",
            "https://radiorecord.hostingradio.ru/rr_main96.aacp",
            "RU",
            "AAC",
            96,
            "dance, edm, electronic",
        ),
        (
            "Radio Record — Phonk",
            "https://radiorecord.hostingradio.ru/phonk96.aacp",
            "RU",
            "AAC",
            96,
            "phonk, drift, bass",
        ),
        (
            "Radio Record — Chill-Out",
            "https://radiorecord.hostingradio.ru/chil96.aacp",
            "RU",
            "AAC",
            96,
            "chillout, lounge, ambient",
        ),
        (
            "Radio Record — Rock",
            "https://radiorecord.hostingradio.ru/rock96.aacp",
            "RU",
            "AAC",
            96,
            "rock, alternative",
        ),
        (
            "Radio Record — Synthwave",
            "https://radiorecord.hostingradio.ru/synth96.aacp",
            "RU",
            "AAC",
            96,
            "synthwave, retro",
        ),
        (
            "Europa Plus",
            "https://ep256.hostingradio.ru:8052/europaplus256.mp3",
            "RU",
            "MP3",
            256,
            "pop, hits, top 40",
        ),
        (
            "Radio Maximum",
            "https://maximum.hostingradio.ru/maximum96.aacp",
            "RU",
            "AAC",
            96,
            "rock, alternative, indie",
        ),
        (
            "Наше Радио",
            "https://nashe1.hostingradio.ru/nashe-256",
            "RU",
            "MP3",
            256,
            "russian rock",
        ),
        (
            "Jazz24",
            "https://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1",
            "US",
            "MP3",
            128,
            "jazz, smooth, classic",
        ),
        (
            "Dance Wave!",
            "https://dancewave.online/dance.mp3",
            "HU",
            "MP3",
            128,
            "dance, club, electronic",
        ),
    ];

    entries
        .iter()
        .enumerate()
        .map(
            |(i, &(name, url, country, codec, bitrate, tags))| RadioStation {
                uuid: format!("curated-{i:02}"),
                name: name.to_string(),
                url_resolved: url.to_string(),
                country: country.to_string(),
                codec: codec.to_string(),
                bitrate,
                tags: tags.to_string(),
            },
        )
        .collect()
}

pub fn direct_station(query: &str, favorites: &[RadioStation]) -> Option<RadioStation> {
    let (scheme, _) = query.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    if let Some(station) = favorites.iter().find(|s| s.url_resolved == query) {
        let mut station = station.clone();
        station.name = crate::core::diagnostics::redact(&station.name);
        return Some(station);
    }
    Some(RadioStation {
        uuid: format!("direct:{query}"),
        name: crate::core::diagnostics::redact(query),
        url_resolved: query.to_owned(),
        country: "URL".into(),
        codec: "STREAM".into(),
        bitrate: 0,
        tags: "прямой поток".into(),
    })
}

pub fn local_stations(query: &str, favorites: &[RadioStation]) -> Vec<RadioStation> {
    let query = query.to_lowercase();
    let mut stations = Vec::new();
    let matches = favorites
        .iter()
        .cloned()
        .chain(curated_stations())
        .filter(|s| {
            query.is_empty()
                || s.name.to_lowercase().contains(&query)
                || s.tags.to_lowercase().contains(&query)
        });
    append_unique(&mut stations, matches);
    stations
}

pub fn append_unique(
    stations: &mut Vec<RadioStation>,
    matches: impl IntoIterator<Item = RadioStation>,
) {
    let mut ids: HashSet<_> = stations.iter().map(|s| s.uuid.clone()).collect();
    let mut urls: HashSet<_> = stations.iter().map(|s| s.url_resolved.clone()).collect();
    for mut station in matches {
        if ids.contains(&station.uuid) || urls.contains(&station.url_resolved) {
            continue;
        }
        ids.insert(station.uuid.clone());
        urls.insert(station.url_resolved.clone());
        station.name = crate::core::diagnostics::redact(&station.name);
        stations.push(station);
    }
}

// Each query owns its response channel. Replacing it discards late results and
// interrupts the previous HTTP request without blocking the YouTube worker.
pub struct CatalogSearch {
    agent: ureq::Agent,
    pub result: Receiver<Result<Vec<RadioStation>, String>>,
}

impl CatalogSearch {
    pub fn spawn(query: String) -> std::io::Result<Self> {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .middleware(crate::core::proxy::route)
            .timeout_global(Some(Duration::from_secs(8)))
            .user_agent(concat!("music-cli/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        let worker = agent.clone();
        let (sender, result) = bounded(1);
        std::thread::Builder::new()
            .name("radio-catalog".into())
            .spawn(move || {
                let _ = sender.send(search_catalog(&worker, &query));
            })?;
        Ok(Self { agent, result })
    }
}

impl Drop for CatalogSearch {
    fn drop(&mut self) {
        self.agent.clone().shutdown();
    }
}

fn search_catalog(agent: &ureq::Agent, query: &str) -> Result<Vec<RadioStation>, String> {
    let mut last_err = String::from("Нет ответа от radio-browser.info");
    for base in RADIO_SERVERS {
        let Ok(mut u) = Url::parse(&format!("{base}/json/stations/search")) else {
            continue;
        };
        {
            let mut pairs = u.query_pairs_mut();
            pairs.append_pair("name", query);
            pairs.append_pair("limit", "40");
            pairs.append_pair("order", "clickcount");
            pairs.append_pair("reverse", "true");
            pairs.append_pair("hidebroken", "true");
            pairs.append_pair("bitrateMin", "64");
        }

        match agent.get(u.as_str()).call() {
            Ok(mut resp) => {
                if let Ok(raw_list) = resp.body_mut().read_json::<Vec<RawStation>>() {
                    let mut results = Vec::new();
                    for s in raw_list {
                        if s.hls.unwrap_or(0) != 0 {
                            continue;
                        }
                        let Some(url) = s.url_resolved.filter(|u| !u.trim().is_empty()).or(s.url)
                        else {
                            continue;
                        };
                        let name = s.name.unwrap_or_default().trim().to_string();
                        if name.is_empty() {
                            continue;
                        }
                        let uuid = s
                            .stationuuid
                            .filter(|id| !id.is_empty())
                            .unwrap_or_else(|| url.clone());
                        results.push(RadioStation {
                            uuid,
                            name,
                            url_resolved: url,
                            country: s.countrycode.unwrap_or_default(),
                            codec: s.codec.unwrap_or_else(|| "MP3".into()),
                            bitrate: s.bitrate.unwrap_or(0),
                            tags: s.tags.unwrap_or_default(),
                        });
                    }
                    return Ok(results);
                }
            }
            Err(e) => {
                last_err = crate::core::diagnostics::redact(&e.to_string());
            }
        }
    }

    Err(format!("Радио-каталог недоступен: {last_err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::App, config::AppConfig, core::types::SourceTab};

    #[test]
    fn radio_lookup_keeps_local_matches_and_drops_superseded_results() {
        let mut favorite = curated_stations().remove(0);
        favorite.name = "My station".into();
        favorite.tags = "TestTag".into();
        let favorites = vec![favorite.clone(), curated_stations().remove(1)];
        let mut stations = local_stations("testTAG", &favorites);
        assert_eq!(stations, [favorite.clone()]);
        let mut duplicate = favorite.clone();
        duplicate.uuid = "other-id".into();
        append_unique(
            &mut stations,
            [duplicate, favorite.clone(), favorites[1].clone()],
        );
        assert_eq!(stations, favorites);

        let (mut app, _, _) = App::for_test(AppConfig::default());
        app.switch_tab(SourceTab::Radio);
        let (sender, result) = bounded(1);
        app.radio_lookup = Some(CatalogSearch {
            agent: ureq::agent(),
            result,
        });
        sender.send(Ok(stations)).unwrap();
        app.search_field_mut().set("HTTPS://example.org/live");
        app.submit_search();
        app.tick(0.0);
        assert!(app.radio_lookup.is_none());
        assert_eq!(app.radio_stations.len(), 1);
        assert_eq!(
            app.radio_stations[0].url_resolved,
            "HTTPS://example.org/live"
        );
    }
}
