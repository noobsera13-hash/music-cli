use url::Url;

fn web_url(raw: &str) -> Option<Url> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

pub(super) fn open(raw: &str) -> bool {
    let Some(url) = web_url(raw) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

        // Pass a single URL to the default browser. A command shell would split
        // OAuth query strings on '&' and reinterpret other URL characters.
        let wide: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
        // SAFETY: wide is NUL-terminated and lives through this call. The other
        // parameters are optional and the result is only used as a status code.
        let status = unsafe {
            ShellExecuteW(
                null_mut(),
                null(),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        (status as isize) > 32
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(url.as_str())
            .spawn()
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_links_keep_query_parameters_and_reject_non_web_targets() {
        let link = "https://example.org/sign-in?device=music-cli&scope=a%20b&lang=ru";
        assert_eq!(web_url(link).unwrap().as_str(), link);
        for invalid in [
            "file:///tmp/song",
            "local.txt",
            "https://example.org/\n",
            "https://user@example.org/",
        ] {
            assert!(web_url(invalid).is_none());
        }
    }
}
