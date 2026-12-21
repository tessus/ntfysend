# ntfysend

A small command line client for publishing messages to a [ntfy](https://ntfy.sh) server. It is a single binary, no async runtime, and TLS that uses the system's certificate store (so self-signed certificates in your LAN work once they are installed in the OS trust store).

## The Why

The official client uses the public server by default. This means that if you forget to setup a config file or the file cannot be accessed for some reason (e.g. it's on a remote share that is temporarily inaccessible), your messages are sent to the public server.
I find this highly insecure and dangerous, but I can understand why the developer did that when starting their project.

For a while I used a bash function with curl to send messages, but in certain situations it turned out to be a bit fragile.

To be clear, I am not trying to reinvent the wheel here. It is my workaround for this one little security related flaw of the official client. It's almost feature complete. I haven't added the `wait-pid` and `wait-cmd` options (yet), because they seem rather unnecessary to me, as it is quicker to use default shell or OS equivalents.
But contrary to the official client, you can also use this one to delete and clear messages from the server.

## Installation

### crates.io

```sh
cargo install ntfysend
```

### Binary releases

See the available binaries on the [releases](https://github.com/tessus/ntfysend/releases/) page.

### Build from source

```sh
git clone https://github.com/tessus/ntfysend.git
cd ntfysend/
cargo install --path .
```

## Usage

```text
ntfysend [OPTIONS..] TOPIC [MESSAGE]
NTFY_TOPIC=.. ntfysend [OPTIONS..] [MESSAGE]
ntfysend -S SEQUENCE_ID [-u USER | -k TOKEN] (--delete | --clear) TOPIC
```

`TOPIC` can also be `host/topic` (uses https by default) or `http(s)://host/topic` to publish to a different server.

```sh
ntfysend mytopic "This is my message"                      # Send a simple message
ntfysend myserver.com/mytopic "Hi"                         # Send to a different server
ntfysend -p high backups "Backups failed"                  # High priority message
ntfysend -T warning,skull backups "Backups failed"         # Add tags/emojis
ntfysend -t Backup -U https://example.com alerts "Done"    # Title, open URL on click
ntfysend -i https://example.com/icon.png alerts "Icon"     # Send notification with custom icon
df -h | ntfysend -t "Disk usage" alerts                    # Message from stdin
NTFY_TOPIC=alerts ntfysend "Hello, world"                  # Topic from environment
ntfysend -u testuser:mypass secret "super secret msg"      # Publish with username/password
ntfysend -k tk_.. other.lan/secret "super secret msg"      # Send to a different server with a token
ntfysend --delay=10s delayed_topic "delayed..."            # Delay message by 10s
ntfysend --at=22:35  delayed_topic "delayed..."            # Send message at 22:35
ntfysend -S my-id mytopic "Update me"                      # Send with sequence ID for updates
ntfysend -S my-id --delete mytopic                         # Delete a notification
ntfysend -S my-id-clear mytopic                            # Clear (dismiss) a notification
ntfysend -f report.pdf alerts "Monthly report"             # Attach a file
cat photo.jpg | ntfysend -f - -n photo.jpg mytopic         # Attach from stdin
```

## Options

| Option                          | Env var            | Description                                         |
|---------------------------------|--------------------|-----------------------------------------------------|
| `-t`, `--title`                 | `NTFY_TITLE`       | message title                                       |
| `-p`, `--priority`              | `NTFY_PRIORITY`    | priority (1=min ... 5=max)                          |
| `-T`, `--tags`, `--tag`         | `NTFY_TAGS`        | comma separated tags and emojis                     |
| `-m`, `--message`               | `NTFY_MESSAGE`     | message body                                        |
| `-A`, `--actions`               | `NTFY_ACTIONS`     | actions JSON array or simple definition             |
| `-a`, `--attach`                | `NTFY_ATTACH`      | URL to send as an external attachment               |
| `-U`, `--click`                 | `NTFY_CLICK`       | URL to open when the notification is clicked        |
| `--markdown`, `--md`            | `NTFY_MARKDOWN`    | message is Markdown                                 |
| `-D`, `--delay`, `--at`, `--in` | `NTFY_DELAY`       | delay or schedule the message                       |
| `-i`, `--icon`                  | `NTFY_ICON`        | icon URL                                            |
| `--template`, `--tpl`           | `NTFY_TEMPLATE`    | template for a JSON message body                    |
| `-S`, `--sequence-id`, `--sid`  | `NTFY_SEQUENCE_ID` | sequence ID for updating notifications              |
| `-f`, `--file`                  |                    | file to upload as an attachment (`-` = stdin)       |
| `-n`, `--filename`, `--name`    | `NTFY_FILENAME`    | attachment filename                                 |
| `--delete` / `--clear`          |                    | delete / dismiss the notification given by `-S`     |
| `-k`, `--token`                 | `NTFY_TOKEN`       | access token                                        |
| `-u`, `--user`                  | `NTFY_USER`        | `username[:password]`                               |
| `-c`, `--config`                | `NTFY_CONFIG`      | config file                                         |
| `-q`, `--quiet`                 | `NTFY_QUIET`       | don't print the response; `-qq` also hides warnings |

Other env vars: `NTFY_URL` (server) and `NTFY_TOPIC`.

## Message

The message is taken from stdin, then the positional argument, then `-m`/`NTFY_MESSAGE`. An empty message is fine, the server supplies a default.

With `-f PATH`, the file is the body and the message goes into the `X-Message` header. Piped stdin is then the message and must be text. With `-f -`, stdin is the attachment.

`--file` cannot be combined with `--attach` or `--template`.

## Configuration

Precedence is always: **command line > environment > config file**. An explicit empty value (`-k ""`) means "no authentication" and blocks the config's credentials.

Without `--config`, the first file found is used (no merging):

1. `$XDG_CONFIG_HOME/ntfysend.toml` (default `~/.config/`)
2. `$XDG_CONFIG_HOME/.ntfysend.toml`
3. `/etc/ntfysend.toml`
4. `~/.config/ntfy/client.yml`
5. `/etc/ntfy/client.yml`

With `--config`, only that file is read, and any problem with it is an error. Files ending in `.yml` or `.yaml` are read as ntfy's `client.yml` format (only `default-host`, `default-token`, `default-user` and `default-password` are used). Everything else is read as TOML:

```toml
url = "https://ntfy.example.com"
token = "tk_xxxxxxxx"          # or: user = "alice", password = "secret"
timezone = "America/Toronto"   # TOML only, see below
```

The config's credentials belong to the config's default server, so they are ignored when the server comes from `NTFY_URL` or from a `host/topic` argument.

## Delay and timezone

With `--delay`, a `Timezone` header is sent. The name is taken from, in order: `TZ`, the config's `timezone`, `/etc/timezone`, the `/etc/localtime` symlink, `timedatectl`. If none works, a warning is printed to stderr (`-qq` silences it) and the server's timezone is used.

## Delete and clear

`--delete` and `--clear` need the sequence ID on the command line (`-S`), not from `NTFY_SEQUENCE_ID`, so a stale variable can't delete anything. Only `-u`, `-k`, `-q`, `-c` and the topic may be combined with them.

## Exit status

Non-zero on usage errors and on HTTP errors. The server's response is printed unless `-q` is given.
