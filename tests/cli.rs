// tests/cli.rs
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, thread};

const CFG: &str = "url = \"http://127.0.0.1:{port}\"\ntoken = \"cfgtok\"\n";

/// Runs ntfysend against a one-shot fake server and returns the raw request.
/// `env_url`: whether NTFY_URL is set; if not, the server must come from the config.
/// `stdin`: bytes piped to the child (None = /dev/null).
fn send_full(
    args: &[&str],
    config: Option<&str>,
    env_url: bool,
    envs: &[(&str, &str)],
    stdin: Option<&[u8]>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let n = s.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                if buf.len() >= i + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
        String::from_utf8_lossy(&buf).into_owned()
    });

    let dir = std::env::temp_dir().join(format!("ntfysend-test-{port}"));
    fs::create_dir_all(&dir).unwrap();
    let cfg_path = dir.join("test.toml");
    fs::write(
        &cfg_path,
        config.unwrap_or("").replace("{port}", &port.to_string()),
    )
    .unwrap();
    let _cleanup = TempFile {
        dir: dir.clone(),
        path: cfg_path.clone(),
    };

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ntfysend"));
    cmd.env_clear()
        .envs(envs.iter().copied())
        .arg("--config")
        .arg(&cfg_path)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    if env_url {
        cmd.env("NTFY_URL", format!("http://127.0.0.1:{port}"));
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(data) = stdin {
        // The child may exit without reading stdin (when it is ignored), so ignore EPIPE.
        let _ = child.stdin.take().unwrap().write_all(data);
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    server.join().unwrap()
}

fn send_with(args: &[&str], config: Option<&str>, env_url: bool, envs: &[(&str, &str)]) -> String {
    send_full(args, config, env_url, envs, None)
}

/// Same as `send_with`, with NTFY_URL set and no extra environment.
fn send(args: &[&str], config: Option<&str>) -> String {
    send_with(args, config, true, &[])
}

/// Same as `send`, with extra environment variables for the child.
fn send_env(args: &[&str], envs: &[(&str, &str)]) -> String {
    send_with(args, None, true, envs)
}

/// Same as `send`, with bytes piped to the child's stdin.
fn send_stdin(args: &[&str], data: &[u8]) -> String {
    send_full(args, None, true, &[], Some(data))
}

/// A temporary file that is deleted, together with its directory, when dropped.
struct TempFile {
    dir: std::path::PathBuf,
    path: std::path::PathBuf,
}

impl std::ops::Deref for TempFile {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).ok();
    }
}

/// Writes a file for upload tests (in the OS temp dir) and returns a guard for it.
fn temp_file(name: &str, content: &[u8]) -> TempFile {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ntfysend-file-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    TempFile { dir, path }
}

/// Runs ntfysend without a server and returns stderr; the run must fail.
fn fail(args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ntfysend"))
        .env_clear()
        .envs(envs.iter().copied())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn sends_topic_and_message() {
    let req = send(&["alerts", "hello"], None);
    assert!(req.starts_with("POST /alerts "));
    assert!(req.ends_with("hello"));
}

#[test]
fn token_flag_sets_bearer() {
    assert!(send(&["-k", "abc", "t", "m"], None).contains("authorization: Bearer abc"));
}

#[test]
fn config_token_ignored_when_env_url_set() {
    let req = send(&["t", "m"], Some("token = \"cfgtok\"\n"));
    assert!(!req.contains("authorization"));
}

#[test]
fn config_token_used_when_url_from_config() {
    let req = send_with(&["t", "m"], Some(CFG), false, &[]);
    assert!(req.contains("authorization: Bearer cfgtok"));
}

#[test]
fn empty_token_blocks_config_token() {
    let req = send_with(&["-k", "", "t", "m"], Some(CFG), false, &[]);
    assert!(!req.contains("authorization"));
}

#[test]
fn markdown_header() {
    assert!(send(&["--md", "t", "m"], None).contains("markdown: yes"));
}

#[test]
fn unicode_title_is_sent() {
    let req = send(&["-t", "안녕하세요 🌍 Hello 世界", "t", "m"], None);
    assert!(req.contains("title: 안녕하세요 🌍 Hello 世界"));
}

#[test]
fn version_flag() {
    let out = Command::new(env!("CARGO_BIN_EXE_ntfysend"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn missing_config_file_is_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_ntfysend"))
        .env_clear()
        .args(["--config", "/nonexistent/ntfysend.toml", "t", "m"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("/nonexistent/ntfysend.toml"));
}

#[test]
fn delete_sends_delete_request() {
    let req = send(&["-S", "abc", "--delete", "alerts"], None);
    assert!(req.starts_with("DELETE /alerts/abc "));
}

#[test]
fn clear_sends_put_request() {
    let req = send(&["-S", "abc", "--clear", "alerts"], None);
    assert!(req.starts_with("PUT /alerts/abc/clear "));
}

#[test]
fn delete_keeps_auth() {
    let req = send(&["-k", "tok", "-S", "abc", "--delete", "alerts"], None);
    assert!(req.contains("authorization: Bearer tok"));
}

#[test]
fn delete_requires_sequence_id() {
    assert!(fail(&["--delete", "alerts"], &[]).contains("-S"));
}

#[test]
fn delete_ignores_sequence_id_from_env() {
    let err = fail(&["--delete", "alerts"], &[("NTFY_SEQUENCE_ID", "abc")]);
    assert!(err.contains("NTFY_SEQUENCE_ID"));
}

#[test]
fn delete_rejects_publish_options() {
    let err = fail(&["-S", "abc", "--delete", "--title", "x", "alerts"], &[]);
    assert!(err.contains("--title"));
}

#[test]
fn delete_and_clear_conflict() {
    assert!(
        fail(&["-S", "a", "--delete", "--clear", "alerts"], &[]).contains("cannot be used with")
    );
}

#[test]
fn bad_sequence_ids() {
    assert!(fail(&["-S", "", "--delete", "alerts"], &[]).contains("empty"));
    assert!(fail(&["-S", "a/b", "--clear", "alerts"], &[]).contains("'/'"));
    assert!(fail(&["-S", "a/b", "alerts", "msg"], &[]).contains("'/'"));
}

#[test]
fn delete_accepts_all_sequence_id_spellings() {
    for flag in ["-S", "--sequence-id", "--sequence_id", "--sid"] {
        let req = send(&[flag, "abc", "--delete", "alerts"], None);
        assert!(req.starts_with("DELETE /alerts/abc "), "{flag}");
    }
}

#[test]
fn publish_uses_options_from_env() {
    // Control for delete_ignores_publish_options_from_env: these env vars do reach a publish.
    let req = send_env(
        &["alerts", "m"],
        &[
            ("NTFY_TITLE", "hello"),
            ("NTFY_PRIORITY", "high"),
            ("NTFY_TAGS", "x"),
        ],
    );
    assert!(req.contains("title: hello"));
    assert!(req.contains("priority: high"));
    assert!(req.contains("tags: x"));
}

#[test]
fn delete_ignores_publish_options_from_env() {
    let req = send_env(
        &["-S", "abc", "--delete", "alerts"],
        &[
            ("NTFY_TITLE", "hello"),
            ("NTFY_PRIORITY", "high"),
            ("NTFY_TAGS", "x"),
        ],
    );
    assert!(req.starts_with("DELETE /alerts/abc "));
    for header in ["title:", "priority:", "tags:", "sequence-id:"] {
        assert!(!req.contains(header), "{header} leaked into the request");
    }
}

#[test]
fn file_is_sent_as_put_body_with_basename() {
    let path = temp_file("report.txt", b"file contents");
    let req = send(&["-f", path.to_str().unwrap(), "alerts"], None);
    assert!(req.starts_with("PUT /alerts "));
    assert!(req.contains("x-filename: report.txt"));
    assert!(req.ends_with("file contents"));
    assert!(!req.contains("x-message:"));
}

#[test]
fn file_message_goes_into_encoded_header() {
    let path = temp_file("a.bin", b"data");
    let req = send(
        &["-f", path.to_str().unwrap(), "alerts", "line one\nline two"],
        None,
    );
    let encoded = STANDARD.encode("line one\nline two");
    assert!(req.contains(&format!("x-message: =?UTF-8?B?{encoded}?=")));
    assert!(!req.contains("line one"));
    assert!(req.ends_with("data"));
}

#[test]
fn filename_overrides_basename() {
    let path = temp_file("orig.txt", b"x");
    for flag in ["-n", "--filename", "--name"] {
        let req = send(
            &["-f", path.to_str().unwrap(), flag, "custom.txt", "alerts"],
            None,
        );
        assert!(req.contains("x-filename: custom.txt"), "{flag}");
        assert!(!req.contains("orig.txt"), "{flag}");
    }
}

#[test]
fn filename_works_with_attach() {
    let req = send(&["-a", "http://x/y", "-n", "n.txt", "alerts", "m"], None);
    assert!(req.starts_with("POST /alerts "));
    assert!(req.contains("attach: http://x/y"));
    assert!(req.contains("x-filename: n.txt"));
}

#[test]
fn file_dash_reads_the_attachment_from_stdin() {
    let req = send_stdin(&["-f", "-", "alerts", "note"], b"from stdin");
    let encoded = STANDARD.encode("note");
    assert!(req.starts_with("PUT /alerts "));
    assert!(req.ends_with("from stdin"));
    assert!(req.contains(&format!("x-message: =?UTF-8?B?{encoded}?=")));
    assert!(!req.contains("x-filename:"));
}

#[test]
fn file_ignores_attach_and_template_from_env() {
    let path = temp_file("e.txt", b"x");
    let req = send_env(
        &["-f", path.to_str().unwrap(), "alerts"],
        &[("NTFY_ATTACH", "http://x/y"), ("NTFY_TEMPLATE", "t")],
    );
    assert!(req.starts_with("PUT /alerts "));
    assert!(!req.contains("attach:") && !req.contains("template:"));
}

#[test]
fn file_conflicts_with_template_and_attach() {
    let path = temp_file("c.txt", b"x");
    let p = path.to_str().unwrap();
    assert!(fail(&["-f", p, "--template", "x", "alerts"], &[]).contains("--template"));
    assert!(fail(&["-f", p, "-a", "http://x", "alerts"], &[]).contains("--attach"));
}

#[test]
fn missing_file_is_an_error() {
    let err = fail(&["-f", "/nonexistent/file.bin", "alerts"], &[]);
    assert!(err.contains("/nonexistent/file.bin"));
}

#[test]
fn delete_rejects_file_options() {
    assert!(fail(&["-S", "a", "--delete", "-f", "x", "alerts"], &[]).contains("--file"));
    assert!(fail(&["-S", "a", "--delete", "-n", "x", "alerts"], &[]).contains("--filename"));
}

#[test]
fn piped_text_becomes_the_message_with_a_file_path() {
    let path = temp_file("p.txt", b"the file");
    let req = send_full(
        &["-f", path.to_str().unwrap(), "alerts", "positional"],
        None,
        true,
        &[],
        Some(b"line one\nline two\n"),
    );
    let piped = STANDARD.encode("line one\nline two\n");
    assert!(req.ends_with("the file"));
    assert!(req.contains(&format!("x-message: =?UTF-8?B?{piped}?=")));
    assert!(!req.contains(&STANDARD.encode("positional")));
}

#[test]
fn empty_stdin_falls_through_to_the_positional_message() {
    let path = temp_file("q.txt", b"the file");
    let req = send_full(
        &["-f", path.to_str().unwrap(), "alerts", "positional"],
        None,
        true,
        &[],
        Some(b""),
    );
    let encoded = STANDARD.encode("positional");
    assert!(req.contains(&format!("x-message: =?UTF-8?B?{encoded}?=")));
}

/// Like `fail`, but with bytes piped to the child's stdin.
fn fail_stdin(args: &[&str], data: &[u8]) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ntfysend"))
        .env_clear()
        .args(args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(data);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn binary_stdin_with_a_file_path_is_an_error() {
    let path = temp_file("i.jpg", b"img");
    let err = fail_stdin(
        &["-f", path.to_str().unwrap(), "alerts"],
        &[0xff, 0xfe, 0x00],
    );
    assert!(err.contains("-f -"));
}

#[test]
fn delay_aliases_send_the_delay_header() {
    for flag in ["-D", "--delay", "--at", "--in"] {
        let req = send_env(&[flag, "30m", "alerts", "m"], &[("TZ", "Asia/Tokyo")]);
        assert!(req.contains("delay: 30m"), "{flag}");
    }
}

#[test]
fn delay_sends_the_timezone_from_tz() {
    let req = send_env(&["-D", "30m", "alerts", "m"], &[("TZ", "Asia/Tokyo")]);
    assert!(req.contains("timezone: Asia/Tokyo"));
}

#[test]
fn timezone_falls_back_to_the_config_file() {
    let req = send(
        &["-D", "30m", "alerts", "m"],
        Some("timezone = \"America/Toronto\"\n"),
    );
    assert!(req.contains("timezone: America/Toronto"));
}

#[test]
fn tz_beats_the_config_timezone() {
    let req = send_with(
        &["-D", "30m", "alerts", "m"],
        Some("timezone = \"America/Toronto\"\n"),
        true,
        &[("TZ", "Asia/Tokyo")],
    );
    assert!(req.contains("timezone: Asia/Tokyo"));
    assert!(!req.contains("America/Toronto"));
}

#[test]
fn no_timezone_header_without_a_delay() {
    // Counterpart of delay_sends_the_timezone_from_tz: TZ alone must not add the header.
    let req = send_env(&["alerts", "m"], &[("TZ", "Asia/Tokyo")]);
    assert!(!req.contains("timezone:"));
}

#[test]
fn icon_header() {
    let req = send(&["-i", "http://x/icon.png", "alerts", "m"], None);
    assert!(req.contains("icon: http://x/icon.png"));
}

#[test]
fn template_header() {
    for flag in ["--template", "--tpl"] {
        let req = send(&[flag, "mytemplate", "alerts", "m"], None);
        assert!(req.contains("template: mytemplate"), "{flag}");
    }
}

#[test]
fn sequence_id_header_when_publishing() {
    for flag in ["-S", "--sequence-id", "--sequence_id", "--sid"] {
        let req = send(&[flag, "abc", "alerts", "m"], None);
        assert!(req.starts_with("POST /alerts "), "{flag}");
        assert!(req.contains("sequence-id: abc"), "{flag}");
    }
}
