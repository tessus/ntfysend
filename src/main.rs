use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{ArgMatches, CommandFactory, FromArgMatches, Parser};
use serde::Deserialize;
use std::error::Error;
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};
use ureq::Agent;
use ureq::http::{HeaderValue, Request};
use ureq::tls::{RootCerts, TlsConfig};

#[cfg(test)]
mod tests;

const EXAMPLES: &str = "\
Examples:
  ntfysend mytopic \"This is my message\"                      # Send a simple message
  ntfysend myserver.com/mytopic \"Hi\"                         # Send to a different server
  ntfysend -p high backups \"Backups failed\"                  # High priority message
  ntfysend -T warning,skull backups \"Backups failed\"         # Add tags/emojis
  ntfysend -t Backup -U https://example.com alerts \"Done\"    # Title, open URL on click
  ntfysend -i https://example.com/icon.png alerts \"Icon\"     # Send notification with custom icon
  df -h | ntfysend -t \"Disk usage\" alerts                    # Message from stdin
  NTFY_TOPIC=alerts ntfysend \"Hello, world\"                  # Topic from environment
  ntfysend -u testuser:mypass secret \"super secret msg\"      # Publish with username/password
  ntfysend -k tk_.. other.lan/secret \"super secret msg\"      # Send to a different server with a token
  ntfysend --delay=10s delayed_topic \"delayed...\"            # Delay message by 10s
  ntfysend --at=22:35  delayed_topic \"delayed...\"            # Send message at 22:35
  ntfysend -S my-id mytopic \"Update me\"                      # Send with sequence ID for updates
  ntfysend -S my-id --delete mytopic                         # Delete a notification
  ntfysend -S my-id-clear mytopic                            # Clear (dismiss) a notification
  ntfysend -f report.pdf alerts \"Monthly report\"             # Attach a file
  cat photo.jpg | ntfysend -f - -n photo.jpg mytopic         # Attach from stdin
";

#[derive(Parser)]
#[command(
    version,
    override_usage = "ntfysend [OPTIONS..] TOPIC [MESSAGE]\n       ntfysend [OPTIONS..] [MESSAGE]           (with NTFY_TOPIC set)\n       ntfysend -S SEQUENCE_ID [-u USER | -k TOKEN] (--delete | --clear) TOPIC",
    after_help = EXAMPLES
    // after_long_help = EXAMPLES
)]
struct Cli {
    /// config file; .yml/.yaml is read as ntfy's client.yml, anything else as TOML
    #[arg(short = 'c', long, env = "NTFY_CONFIG")]
    config: Option<PathBuf>,

    /// message title
    #[arg(short, long, env = "NTFY_TITLE")]
    title: Option<String>,

    /// message body
    #[arg(short, long, env = "NTFY_MESSAGE")]
    message: Option<String>,

    /// priority of the message (1=min, 2=low, 3=default, 4=high, 5=max)
    #[arg(short, long, env = "NTFY_PRIORITY")]
    priority: Option<String>,

    /// comma separated list of tags and emojis
    #[arg(short = 'T', long, visible_alias = "tag", env = "NTFY_TAGS")]
    tags: Option<String>,

    /// delay/schedule message (e.g. 30m, tomorrow 10am, unix timestamp)
    #[arg(short = 'D', long, visible_aliases = ["at", "in"], env = "NTFY_DELAY")]
    delay: Option<String>,

    /// URL to open when notification is clicked
    #[arg(short = 'U', long, env = "NTFY_CLICK")]
    click: Option<String>,

    /// URL to use as notification icon
    #[arg(short = 'i', long, env = "NTFY_ICON")]
    icon: Option<String>,

    /// actions JSON array or simple definition
    #[arg(short = 'A', long, env = "NTFY_ACTIONS")]
    actions: Option<String>,

    /// URL to send as an external attachment
    #[arg(short = 'a', long, env = "NTFY_ATTACH")]
    attach: Option<String>,

    /// message is formatted as Markdown
    #[arg(long, visible_alias = "md", env = "NTFY_MARKDOWN")]
    markdown: bool,

    /// use templates to transform JSON message body
    #[arg(long, visible_alias = "tpl", env = "NTFY_TEMPLATE")]
    template: Option<String>,

    /// filename for the attachment (also works with --attach)
    #[arg(short = 'n', long, visible_alias = "name", env = "NTFY_FILENAME")]
    filename: Option<String>,

    /// sequence ID for updating notifications
    #[arg(short = 'S', long, visible_aliases = ["sequence_id", "sid"], env = "NTFY_SEQUENCE_ID")]
    sequence_id: Option<String>,

    /// file to upload as an attachment ("-" reads it from stdin; with a path, piped text is the message)
    #[arg(short = 'f', long, value_name = "PATH")]
    file: Option<PathBuf>,

    /// username[:password] used to auth against the server
    #[arg(
        short = 'u',
        long,
        env = "NTFY_USER",
        hide_env_values = true,
        conflicts_with = "token"
    )]
    user: Option<String>,

    /// access token used to auth against the server
    #[arg(short = 'k', long, env = "NTFY_TOKEN", hide_env_values = true)]
    token: Option<String>,

    /// delete the notification given by -S/--sequence-id
    #[arg(long, conflicts_with = "clear")]
    delete: bool,

    /// clear (dismiss) the notification given by -S/--sequence-id
    #[arg(long)]
    clear: bool,

    /// do not print the server response (-qq: also no warnings)
    #[arg(short, long, action = clap::ArgAction::Count, env = "NTFY_QUIET")]
    quiet: u8,

    // TOPIC [MESSAGE]; documented in the usage lines and examples instead
    #[arg(hide = true)]
    args: Vec<String>,
}

#[derive(Deserialize, Default)]
struct Config {
    url: Option<String>,
    token: Option<String>,
    user: Option<String>,
    password: Option<String>,
    timezone: Option<String>,
}

fn main() -> ExitCode {
    let matches = Cli::command().get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    match run(cli, &matches) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ntfysend: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli, matches: &ArgMatches) -> Result<(), Box<dyn Error>> {
    // --delete/--clear: only -u, -k, -q, -c and the topic are allowed, and the sequence
    // ID must come from the command line.
    if cli.sequence_id.as_deref().is_some_and(|s| s.contains('/')) {
        return Err("sequence ID must not contain '/'".into());
    }
    let publishing = !cli.delete && !cli.clear;
    let seq_id = if publishing {
        None
    } else {
        reject_publish_options(matches)?;
        let flag = if cli.delete { "--delete" } else { "--clear" };
        Some(required_sequence_id(
            matches,
            cli.sequence_id.as_deref(),
            flag,
        )?)
    };

    // --file: the body is the file. Options that also set the body or an attachment are
    // an error when given on the command line, and ignored when they come from env vars.
    let with_file = cli.file.is_some();
    if with_file {
        use clap::parser::ValueSource;
        for id in ["template", "attach"] {
            if matches.value_source(id) == Some(ValueSource::CommandLine) {
                return Err(format!("--file cannot be used with --{id}").into());
            }
        }
    }

    // Topic: NTFY_TOPIC if set, otherwise the first positional.
    let mut pos = cli.args.into_iter();
    let mut topic = match env::var("NTFY_TOPIC") {
        Ok(t) if !t.is_empty() => t,
        _ => pos.next().unwrap_or_default(),
    };
    let arg_message = pos.next().filter(|m| !m.is_empty());
    if topic.is_empty() {
        return Err("no topic set".into());
    }

    // HTTP method and the path after the topic.
    let (method, suffix) = match &seq_id {
        Some(id) if cli.delete => ("DELETE", format!("/{id}")),
        Some(id) => ("PUT", format!("/{id}/clear")),
        None if with_file => ("PUT", String::new()),
        None => ("POST", String::new()),
    };

    // Request body, and what goes into headers instead when a file is uploaded.
    // - publish: piped stdin > positional > -m / NTFY_MESSAGE. An empty body is fine, the
    //   server writes the default message.
    // - --file: the body is the file ("-" is stdin). For a path, piped stdin is the message,
    //   as in the official client, but it must be text. The message (stdin > positional >
    //   -m / NTFY_MESSAGE) goes into the X-Message header.
    // - --delete/--clear: no body, and stdin is never read.
    let mut body = Vec::new();
    let mut file_message: Option<String> = None;
    let mut file_name: Option<String> = None;
    if !publishing {
        if arg_message.is_some() && cli.quiet < 2 {
            eprintln!("ntfysend: warning: the message is ignored with --delete and --clear");
        }
    } else if let Some(path) = cli.file.as_deref() {
        if path.as_os_str().is_empty() {
            return Err("--file must not be empty".into());
        }
        let mut stdin_message = None;
        if path == Path::new("-") {
            io::stdin().read_to_end(&mut body)?;
        } else {
            body = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            file_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if !io::stdin().is_terminal() {
                let mut piped = Vec::new();
                io::stdin().read_to_end(&mut piped)?;
                let text = String::from_utf8(piped)
                    .map_err(|_| "stdin is not text; to attach binary data from stdin use -f -")?;
                stdin_message = Some(text).filter(|t| !t.is_empty());
            }
        }
        file_message = stdin_message
            .or(arg_message)
            .or(cli.message)
            .filter(|m| !m.is_empty());
    } else {
        if !io::stdin().is_terminal() {
            io::stdin().read_to_end(&mut body)?;
        }
        if body.is_empty() {
            body = arg_message.or(cli.message).unwrap_or_default().into_bytes();
        }
    }

    // Precedence: command line > env > config file.
    let cfg = load_config(cli.config.as_deref().filter(|p| !p.as_os_str().is_empty()))?;
    let env_url = env::var("NTFY_URL").ok().filter(|u| !u.is_empty());
    let mut cfg_creds = env_url.is_none();
    let mut url = env_url.or(cfg.url.clone());

    // A topic of the form [scheme://]host/topic overrides the server. The config
    // file's credentials belong to the config's server, so they are not used.
    if let Some((base, name)) = topic
        .rsplit_once('/')
        .map(|(b, n)| (b.to_owned(), n.to_owned()))
    {
        url = Some(
            if base.starts_with("http://") || base.starts_with("https://") {
                base
            } else {
                format!("https://{base}")
            },
        );
        cfg_creds = false;
        topic = name;
    }
    let url = url.filter(|u| !u.is_empty()).ok_or("no server set")?;
    let auth = authorization(cli.token, cli.user, cfg_creds.then_some(&cfg));

    let timezone = if publishing && cli.delay.as_deref().is_some_and(|d| !d.is_empty()) {
        let tz = detect_timezone(&cfg);
        if tz.is_none() && cli.quiet < 2 {
            eprintln!(
                "ntfysend: warning: could not determine the local timezone, the server's \
                 timezone is used for --delay (set TZ or `timezone` in the config file)"
            );
        }
        tz
    } else {
        None
    };

    let agent: Agent = Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false) // keep the body so we can print it
        .build()
        .into();

    let fields = [
        ("authorization", auth),
        ("title", cli.title),
        ("tags", cli.tags),
        ("actions", cli.actions),
        ("priority", cli.priority),
        ("click", cli.click),
        ("attach", cli.attach.filter(|_| !with_file)),
        ("delay", cli.delay),
        ("timezone", timezone),
        ("icon", cli.icon),
        ("template", cli.template.filter(|_| !with_file)),
        ("sequence-id", cli.sequence_id),
        ("markdown", cli.markdown.then(|| "yes".to_string())),
        ("x-filename", cli.filename.or(file_name)),
        ("x-message", file_message.map(|m| encode_rfc2047(&m))),
    ];
    let mut req = Request::builder().method(method).uri(format!(
        "{}/{}{}",
        url.trim_end_matches('/'),
        topic,
        suffix
    ));
    for (name, value) in fields {
        // Env-provided publish options must not leak into --delete/--clear.
        if !publishing && name != "authorization" {
            continue;
        }
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            req = req.header(name, HeaderValue::from_bytes(v.as_bytes())?);
        }
    }

    let mut resp = agent.run(req.body(&body[..])?)?;
    let status = resp.status();
    if cli.quiet == 0 {
        io::copy(&mut resp.body_mut().as_reader(), &mut io::stdout().lock())?;
    }
    if !status.is_success() {
        return Err(format!("server returned {status}").into());
    }
    Ok(())
}

/// Authorization header value, or None to send no auth.
/// The first level (CLI/env, then config) that sets a token or user decides;
/// an empty string at that level means "no auth", so it blocks the fallback.
fn authorization(
    token: Option<String>,
    user: Option<String>,
    cfg: Option<&Config>,
) -> Option<String> {
    let (token, user) = if token.is_some() || user.is_some() {
        (token, user)
    } else if let Some(c) = cfg {
        let user = c.user.as_deref().map(|u| match &c.password {
            Some(p) => format!("{u}:{p}"),
            None => u.to_string(),
        });
        (c.token.clone(), user)
    } else {
        (None, None)
    };

    match (
        token.filter(|t| !t.is_empty()),
        user.filter(|u| !u.is_empty()),
    ) {
        (Some(t), _) => Some(format!("Bearer {t}")),
        (None, Some(u)) => {
            let creds = if u.contains(':') { u } else { format!("{u}:") };
            Some(format!("Basic {}", STANDARD.encode(creds)))
        }
        _ => None,
    }
}

/// An explicit path is used alone and any problem with it is an error.
/// Otherwise the first file found wins, with no merging:
/// $XDG_CONFIG_HOME/ntfysend.toml, .ntfysend.toml, ~/.config/ntfy/client.yml, /etc/ntfy/client.yml
fn load_config(explicit: Option<&Path>) -> Result<Config, Box<dyn Error>> {
    if let Some(path) = explicit {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        return parse_file(path, &text);
    }

    let home = env::var("HOME").unwrap_or_default();
    let xdg = env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.config"));

    let candidates = [
        format!("{xdg}/ntfysend.toml"),
        format!("{xdg}/.ntfysend.toml"),
        "/etc/ntfysend.toml".to_string(),
        format!("{home}/.config/ntfy/client.yml"),
        "/etc/ntfy/client.yml".to_string(),
    ];
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            return parse_file(Path::new(&path), &text);
        }
    }
    Ok(Config::default())
}

/// .yml/.yaml: ntfy's client.yml format. Anything else: TOML.
fn parse_file(path: &Path, text: &str) -> Result<Config, Box<dyn Error>> {
    let is_yaml = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yml") || e.eq_ignore_ascii_case("yaml"));
    if is_yaml {
        Ok(parse_yaml(text))
    } else {
        toml::from_str(text).map_err(|e| format!("{}: read as TOML: {e}", path.display()).into())
    }
}

fn parse_yaml(text: &str) -> Config {
    let get = |key: &str| {
        text.lines().find_map(|l| {
            let v = l.strip_prefix(key)?.strip_prefix(':')?;
            Some(v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        })
    };
    Config {
        url: get("default-host"),
        token: get("default-token"),
        user: get("default-user"),
        password: get("default-password"),
        timezone: None,
    }
}

fn detect_timezone(cfg: &Config) -> Option<String> {
    let valid = |s: String| {
        let s = s.trim().trim_start_matches(':').to_string();
        (s.contains('/') || s == "UTC").then_some(s)
    };
    env::var("TZ")
        .ok()
        .and_then(valid)
        .or_else(|| cfg.timezone.clone().filter(|t| !t.is_empty()))
        .or_else(|| fs::read_to_string("/etc/timezone").ok().and_then(valid))
        .or_else(|| {
            // /etc/localtime -> .../zoneinfo/America/Toronto (Linux and macOS)
            let link = fs::read_link("/etc/localtime").ok()?;
            let (_, name) = link.to_str()?.rsplit_once("zoneinfo/")?;
            valid(
                name.trim_start_matches("posix/")
                    .trim_start_matches("right/")
                    .to_string(),
            )
        })
        .or_else(|| {
            let out = Command::new("timedatectl")
                .args(["show", "--value", "-p", "Timezone"])
                .output()
                .ok()?;
            valid(String::from_utf8(out.stdout).ok()?)
        })
}

/// With --delete/--clear only -u, -k, -q, -c and the topic are allowed. Publish options
/// given on the command line are an error; values from env vars are ignored.
fn reject_publish_options(m: &ArgMatches) -> Result<(), String> {
    use clap::parser::ValueSource;
    const PUBLISH: [&str; 13] = [
        "title", "priority", "tags", "message", "actions", "attach", "click", "markdown", "delay",
        "icon", "template", "file", "filename",
    ];
    for id in PUBLISH {
        if m.value_source(id) == Some(ValueSource::CommandLine) {
            return Err(format!("--{id} cannot be used with --delete or --clear"));
        }
    }
    Ok(())
}

/// The sequence ID for --delete/--clear. It must be given on the command line, so a stale
/// NTFY_SEQUENCE_ID can never delete anything.
fn required_sequence_id(m: &ArgMatches, id: Option<&str>, flag: &str) -> Result<String, String> {
    use clap::parser::ValueSource;
    match (id, m.value_source("sequence_id")) {
        (None, _) => Err(format!(
            "{flag} requires the sequence ID (-S/--sequence-id)"
        )),
        (Some(_), Some(ValueSource::EnvVariable)) => Err(format!(
            "{flag} requires the sequence ID on the command line (-S), not from NTFY_SEQUENCE_ID"
        )),
        (Some(""), _) => Err("sequence ID must not be empty".into()),
        (Some(id), _) => Ok(id.to_string()),
    }
}

/// RFC 2047 encoded word, so a multi-line message fits into a header value.
fn encode_rfc2047(s: &str) -> String {
    format!("=?UTF-8?B?{}?=", STANDARD.encode(s))
}
