use super::*;

#[test]
fn playable_url_validator_reports_specific_failure_classes() {
    assert_eq!(
        validate_playable_url(SearchSource::Jamendo, "   ").unwrap_err(),
        PlayableUrlError::Empty
    );
    assert_eq!(
        validate_playable_url(
            SearchSource::Jamendo,
            &"x".repeat(MAX_PLAYABLE_URL_BYTES + 1)
        )
        .unwrap_err(),
        PlayableUrlError::TooLong {
            max: MAX_PLAYABLE_URL_BYTES
        }
    );
    assert_eq!(
        validate_playable_url(SearchSource::Jamendo, "https://user@example.com/a").unwrap_err(),
        PlayableUrlError::Credentials
    );
    assert_eq!(
        validate_playable_url(SearchSource::Jamendo, "https://service.localhost/a").unwrap_err(),
        PlayableUrlError::Localhost
    );
    assert_eq!(
        validate_playable_url(SearchSource::Jamendo, "http://0.0.0.0/a").unwrap_err(),
        PlayableUrlError::BlockedIp("0.0.0.0".to_owned())
    );
    assert_eq!(
        validate_playable_url(SearchSource::Jamendo, "mailto:test@example.com").unwrap_err(),
        PlayableUrlError::UnsupportedScheme("mailto".to_owned())
    );
}

#[test]
fn playable_url_error_display_is_specific_for_every_failure_class() {
    let cases = [
        (PlayableUrlError::Empty, "playable URL is empty"),
        (
            PlayableUrlError::TooLong { max: 8192 },
            "playable URL exceeds 8192 bytes",
        ),
        (
            PlayableUrlError::ControlCharacter,
            "playable URL contains a control character",
        ),
        (
            PlayableUrlError::Invalid("relative URL without a base".to_owned()),
            "invalid playable URL: relative URL without a base",
        ),
        (
            PlayableUrlError::UnsupportedScheme("file".to_owned()),
            "unsupported playable URL scheme: file",
        ),
        (
            PlayableUrlError::MissingHost,
            "playable URL is missing a host",
        ),
        (
            PlayableUrlError::Credentials,
            "playable URL must not include credentials",
        ),
        (
            PlayableUrlError::Localhost,
            "playable URL host is local-only",
        ),
        (
            PlayableUrlError::BlockedIp("127.0.0.1".to_owned()),
            "playable URL host is not public: 127.0.0.1",
        ),
        (
            PlayableUrlError::DnsResolution {
                host: "stream.example".to_owned(),
            },
            "playable URL host did not resolve: stream.example",
        ),
        (
            PlayableUrlError::DestinationBlockedIp {
                host: "stream.example".to_owned(),
                ip: "10.0.0.1".to_owned(),
            },
            "playable URL host resolved to a non-public address: stream.example -> 10.0.0.1",
        ),
        (
            PlayableUrlError::RedirectLimit { max: 5 },
            "playable URL exceeded 5 redirects",
        ),
        (
            PlayableUrlError::RedirectMissingLocation,
            "playable URL redirect is missing a Location header",
        ),
        (
            PlayableUrlError::RedirectInvalid("bad URL".to_owned()),
            "invalid playable URL redirect target: bad URL",
        ),
        (
            PlayableUrlError::ProbeFailed("timeout".to_owned()),
            "playable URL destination probe failed: timeout",
        ),
    ];

    for (error, expected) in cases {
        assert_eq!(error.to_string(), expected);
    }
}
