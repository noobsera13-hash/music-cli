use std::sync::RwLock;
use ureq::http::Uri;
use ureq::{Proxy, RequestExt};

static SETTING: RwLock<Option<String>> = RwLock::new(None);

pub fn configure(value: Option<&str>) {
    *SETTING.write().unwrap_or_else(|e| e.into_inner()) = value.map(str::to_owned);
}

fn env(name: &str) -> Option<String> {
    std::env::var(name.to_ascii_lowercase())
        .or_else(|_| std::env::var(name))
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn selected<'a>(
    scheme: &str,
    setting: Option<&'a str>,
    http: Option<&'a str>,
    https: Option<&'a str>,
    all: Option<&'a str>,
) -> Option<&'a str> {
    setting
        .or(if scheme == "http" { http } else { https })
        .or(all)
}

fn parse(value: &str, bypass: &str) -> Option<Proxy> {
    let source = Proxy::new(value.trim()).ok()?;
    let mut builder = Proxy::builder(source.protocol())
        .host(source.host())
        .port(source.port())
        .resolve_target(source.resolve_target());
    if let Some(user) = source.username() {
        builder = builder.username(user);
    }
    if let Some(password) = source.password() {
        builder = builder.password(password);
    }
    for entry in bypass
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        // Bare domains match the host and its subdomains, as in yt-dlp.
        let entry = entry.trim_start_matches('.');
        builder = builder.no_proxy(entry);
        if entry != "*"
            && !entry.contains('*')
            && !entry.contains(':')
            && entry.parse::<std::net::IpAddr>().is_err()
        {
            builder = builder.no_proxy(&format!("*.{entry}"));
        }
    }
    builder.build().ok()
}

pub fn validate(value: &str) -> bool {
    parse(value, "").is_some()
}

const INVALID_PROXY: &str = "Некорректный адрес прокси. Проверь O и переменные окружения";

fn for_scheme(scheme: &str) -> Result<Option<Proxy>, &'static str> {
    let setting = SETTING.read().unwrap_or_else(|e| e.into_inner());
    let http = env("HTTP_PROXY");
    let https = env("HTTPS_PROXY");
    let all = env("ALL_PROXY");
    let bypass = env("NO_PROXY");
    let value = selected(
        scheme,
        setting.as_deref(),
        http.as_deref(),
        https.as_deref(),
        all.as_deref(),
    );
    value
        .map(|value| parse(value, bypass.as_deref().unwrap_or("")).ok_or(INVALID_PROXY))
        .transpose()
}

pub fn route(
    request: ureq::http::Request<ureq::SendBody>,
    next: ureq::middleware::MiddlewareNext<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let proxy = for_scheme(request.uri().scheme_str().unwrap_or("https"))
        .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))?;
    apply(request, next, proxy)
}

fn apply(
    request: ureq::http::Request<ureq::SendBody>,
    next: ureq::middleware::MiddlewareNext<'_>,
    proxy: Option<Proxy>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    if proxy.is_none() {
        return next.handle(request);
    }
    // ureq evaluates the bypass against each redirect target as well.
    let config = request
        .middleware_config()
        .expect("agent middleware has request configuration");
    next.handle(config.proxy(proxy).build())
}

fn endpoint(proxy: &Proxy) -> String {
    format!("{}:{}", proxy.host(), proxy.port())
}

pub fn status() -> String {
    let describe = |scheme| match for_scheme(scheme) {
        Ok(Some(proxy)) => endpoint(&proxy),
        Ok(None) => "напрямую".into(),
        Err(_) => "неверный адрес".into(),
    };
    format!("HTTP {} · HTTPS {}", describe("http"), describe("https"))
}

pub fn helper_proxy(url: &str) -> Result<String, &'static str> {
    let uri = url
        .parse::<Uri>()
        .map_err(|_| "Некорректный адрес YouTube")?;
    Ok(for_scheme(uri.scheme_str().unwrap_or("https"))?
        .filter(|proxy| !proxy.is_no_proxy(&uri))
        .map_or_else(String::new, |proxy| proxy.uri().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_overrides_scheme_then_all() {
        assert_eq!(
            selected(
                "https",
                Some("config"),
                Some("http"),
                Some("https"),
                Some("all")
            ),
            Some("config")
        );
        assert_eq!(
            selected("http", None, Some("http"), Some("https"), Some("all")),
            Some("http")
        );
        assert_eq!(
            selected("https", None, Some("http"), None, Some("all")),
            Some("all")
        );
        assert_eq!(selected("https", None, Some("http"), None, None), None);
    }

    #[test]
    fn middleware_keeps_request_options_and_bypasses_proxy_for_loopback() {
        use crate::core::stream::http_source::tests::{Server, response};
        let server = Server::start(|_| response("418 Teapot", "", b"direct"));
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .middleware(
                |req: ureq::http::Request<ureq::SendBody>,
                 next: ureq::middleware::MiddlewareNext<'_>| {
                    apply(
                        req,
                        next,
                        parse("http://user:secret@127.0.0.1:1", "127.0.0.1"),
                    )
                },
            )
            .build()
            .new_agent();
        let mut response = agent
            .get(&server.url)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .unwrap();
        assert_eq!(response.status().as_u16(), 418);
        assert_eq!(response.body_mut().read_to_string().unwrap(), "direct");
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn bypass_checks_domain_boundaries_and_display_redacts_credentials() {
        let proxy = parse(
            "http://user:secret@proxy.test:8080",
            ".inside.test,127.0.0.1",
        )
        .unwrap();
        for host in ["inside.test", "a.inside.test", "127.0.0.1"] {
            assert!(proxy.is_no_proxy(&format!("https://{host}/").parse().unwrap()));
        }
        assert!(!proxy.is_no_proxy(&"https://fakeinside.test/".parse().unwrap()));
        assert_eq!(endpoint(&proxy), "proxy.test:8080");
        assert_eq!(proxy.password(), Some("secret"));
        assert!(
            parse("proxy.test", "*")
                .unwrap()
                .is_no_proxy(&"https://x.test/".parse().unwrap())
        );
    }
}
