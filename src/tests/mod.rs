// src/tests/mod.rs
use super::*;
use clap::parser::ValueSource;

fn cfg() -> Config {
    Config {
        token: Some("cfgtok".into()),
        ..Default::default()
    }
}

#[test]
fn token_gives_bearer() {
    assert_eq!(
        authorization(Some("abc".into()), None, None).as_deref(),
        Some("Bearer abc")
    );
}

#[test]
fn user_gives_basic() {
    let a = authorization(None, Some("alice:secret".into()), None);
    assert_eq!(a.as_deref(), Some("Basic YWxpY2U6c2VjcmV0"));
}

#[test]
fn user_without_password_gets_empty_password() {
    let a = authorization(None, Some("alice".into()), None);
    assert_eq!(a.as_deref(), Some("Basic YWxpY2U6"));
}

#[test]
fn config_is_fallback() {
    assert_eq!(
        authorization(None, None, Some(&cfg())).as_deref(),
        Some("Bearer cfgtok")
    );
}

#[test]
fn cli_beats_config() {
    let a = authorization(Some("cli".into()), None, Some(&cfg()));
    assert_eq!(a.as_deref(), Some("Bearer cli"));
}

#[test]
fn explicit_empty_blocks_config() {
    assert_eq!(authorization(Some("".into()), None, Some(&cfg())), None);
    assert_eq!(authorization(None, Some("".into()), Some(&cfg())), None);
}

#[test]
fn config_user_and_password() {
    let c = Config {
        user: Some("bob".into()),
        password: Some("pw".into()),
        ..Default::default()
    };
    let a = authorization(None, None, Some(&c));
    assert_eq!(a.as_deref(), Some("Basic Ym9iOnB3"));
}

#[test]
fn yaml_keys_and_empty_values() {
    let c = parse_yaml(
        "default-host: https://ntfy.example.com\ndefault-token: \n# default-user:\ndefault-password: \"\"\n",
    );
    assert_eq!(c.url.as_deref(), Some("https://ntfy.example.com"));
    assert_eq!(c.token.as_deref(), Some(""));
    assert_eq!(c.user, None);
    assert_eq!(c.password.as_deref(), Some(""));
    assert_eq!(c.timezone, None);
}

#[test]
fn extension_selects_parser() {
    let yml = "default-token: abc\n";
    assert_eq!(
        parse_file(Path::new("client.yml"), yml)
            .unwrap()
            .token
            .as_deref(),
        Some("abc")
    );
    assert_eq!(
        parse_file(Path::new("x.YAML"), yml)
            .unwrap()
            .token
            .as_deref(),
        Some("abc")
    );

    // anything else is TOML, so YAML content fails with a message naming file and format
    let err = parse_file(Path::new("client.conf"), yml)
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("client.conf") && err.contains("TOML"));
}

#[test]
fn toml_config() {
    let c = parse_file(
        Path::new("c.toml"),
        "url = \"https://x\"\ntimezone = \"Asia/Tokyo\"\n",
    )
    .unwrap();
    assert_eq!(c.url.as_deref(), Some("https://x"));
    assert_eq!(c.timezone.as_deref(), Some("Asia/Tokyo"));
}

/// Parse a fake command line (no process environment is modified).
fn matches(args: &[&str]) -> ArgMatches {
    Cli::command()
        .try_get_matches_from(std::iter::once("ntfysend").chain(args.iter().copied()))
        .unwrap()
}

#[test]
fn sequence_id_aliases_share_one_argument() {
    for flag in ["-S", "--sequence-id", "--sequence_id", "--sid"] {
        let m = matches(&[flag, "abc", "t"]);
        assert_eq!(
            m.value_source("sequence_id"),
            Some(ValueSource::CommandLine),
            "{flag}"
        );
    }
}

#[test]
fn required_sequence_id_accepts_command_line_id() {
    let m = matches(&["-S", "abc", "--delete", "t"]);
    assert_eq!(
        required_sequence_id(&m, Some("abc"), "--delete"),
        Ok("abc".to_string())
    );
}

#[test]
fn required_sequence_id_requires_an_id() {
    let m = matches(&["--delete", "t"]);
    let err = required_sequence_id(&m, None, "--delete").unwrap_err();
    assert!(err.contains("--delete") && err.contains("-S"));
}

#[test]
fn required_sequence_id_rejects_empty_id() {
    let m = matches(&["-S", "", "--clear", "t"]);
    let err = required_sequence_id(&m, Some(""), "--clear").unwrap_err();
    assert!(err.contains("empty"));
}

#[test]
fn delete_allows_auth_quiet_and_config() {
    let m = matches(&[
        "-S", "a", "--delete", "-u", "bob", "-q", "-c", "/x.toml", "t",
    ]);
    assert!(reject_publish_options(&m).is_ok());
}

#[test]
fn delete_rejects_each_publish_option_on_the_command_line() {
    let cases: [(&[&str], &str); 9] = [
        (&["-t", "x"], "title"),
        (&["-p", "high"], "priority"),
        (&["-T", "x"], "tags"),
        (&["-m", "x"], "message"),
        (&["-A", "x"], "actions"),
        (&["-a", "x"], "attach"),
        (&["-U", "x"], "click"),
        (&["--md"], "markdown"),
        (&["--tpl", "x"], "template"),
    ];
    for (opt, id) in cases {
        let mut args = vec!["-S", "a", "--delete"];
        args.extend_from_slice(opt);
        args.push("t");
        let err = reject_publish_options(&matches(&args)).unwrap_err();
        assert!(err.contains(id), "{opt:?}: {err}");
    }
}

#[test]
fn delete_rejects_delay_and_icon() {
    for (opt, id) in [(["--in", "1h"], "delay"), (["-i", "http://x"], "icon")] {
        let m = matches(&["-S", "a", "--clear", opt[0], opt[1], "t"]);
        assert!(reject_publish_options(&m).unwrap_err().contains(id));
    }
}

#[test]
fn rfc2047_encodes_newlines_without_raw_control_characters() {
    assert_eq!(encode_rfc2047("a\nb"), "=?UTF-8?B?YQpi?=");
}

#[test]
fn filename_aliases() {
    for flag in ["-n", "--filename", "--name"] {
        let m = matches(&[flag, "x.txt", "t"]);
        assert_eq!(
            m.value_source("filename"),
            Some(ValueSource::CommandLine),
            "{flag}"
        );
    }
}
