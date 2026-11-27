//! SMTP submission client: TLS from the first byte (port 465) or `STARTTLS` (port 587),
//! `AUTH PLAIN`, one message per connection. Every step has a time limit; replies are read
//! with bounded lines. Failures are reported as a fixed word or the SMTP reply code, never
//! the server's text, so nothing a server says reaches a plain column.
//!
//! Only public addresses are dialled (the shared outbound rule), and the password is read
//! from a file nobody but its owner and group may read. Plain SMTP exists only for tests.
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use base64::Engine as _;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::rustls::{self, pki_types::ServerName, ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

use super::outbox::Outcome;
use super::{Message, Settings, Tls};

/// Limit on each network step (resolve, connect, handshake, one command and its reply).
const STEP: Duration = Duration::from_secs(30);
/// Limit on a whole delivery.
const TOTAL: Duration = Duration::from_secs(120);
const MAX_LINE: u64 = 1024;
const MAX_REPLY_LINES: usize = 64;
const MAX_PASSWORD_BYTES: u64 = 1024;

/// The SMTP password from `path`: a regular file (not a link) that gives others no access,
/// holding one line. Refused otherwise, before its content is read.
pub fn read_password(path: &Path) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !std::fs::symlink_metadata(path)?.file_type().is_file() {
            bail!("Mail password file is not a regular file");
        }
        let file = std::fs::File::open(path)?;
        let metadata = file.metadata()?;
        if metadata.permissions().mode() & 0o007 != 0 {
            bail!("Mail password file must not be readable by others");
        }
        if metadata.len() > MAX_PASSWORD_BYTES {
            bail!("Mail password file is too large");
        }
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut std::io::Read::take(file, MAX_PASSWORD_BYTES),
            &mut text,
        )?;
        let password = text.trim_end_matches(['\r', '\n']);
        if password.is_empty() || password.chars().any(char::is_control) {
            bail!("Mail password file must hold one line");
        }
        Ok(password.to_owned())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        bail!("Mail sending needs a Unix server")
    }
}

/// Whether the sender may dial `ip`: not loopback, private, link-local, shared (100.64/10),
/// documentation, multicast, reserved or unspecified space.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b))
                || (a == 192 && b == 0 && c == 0))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(mapped));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80
                || (first == 0x2001 && v6.segments()[1] == 0x0db8)
                || first == 0x0064
                || first == 0x0100)
        }
    }
}

/// `seconds` since the Unix epoch as an RFC 5322 date in UTC.
#[must_use]
pub fn date(seconds: i64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    // Days to a civil date (proleptic Gregorian), H. Hinnant's algorithm.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} +0000",
        DAYS[usize::try_from((days + 4).rem_euclid(7)).unwrap_or(0)],
        MONTHS[usize::try_from(month - 1).unwrap_or(0)],
        time / 3_600,
        time % 3_600 / 60,
        time % 60
    )
}

/// The message as sent after `DATA`: fixed headers, CRLF lines, leading dots doubled, ending
/// with the lone dot.
#[must_use]
pub fn format(settings: &Settings, message: &Message, now: i64) -> String {
    let domain = settings
        .from_address
        .rsplit_once('@')
        .map_or("localhost", |(_, domain)| domain);
    let mut text = format!(
        "From: \"{}\" <{}>\r\nTo: <{}>\r\n",
        settings.from_name, settings.from_address, message.to
    );
    if let Some(reply_to) = &settings.reply_to {
        text.push_str(&format!("Reply-To: <{reply_to}>\r\n"));
    }
    text.push_str(&format!(
        "Subject: {}\r\nDate: {}\r\nMessage-ID: <{}@{domain}>\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\
         Auto-Submitted: auto-generated\r\n\r\n",
        message.subject,
        date(now),
        uuid::Uuid::new_v4().simple()
    ));
    for line in message.body.replace("\r\n", "\n").split('\n') {
        if line.starts_with('.') {
            text.push('.');
        }
        text.push_str(line);
        text.push_str("\r\n");
    }
    text.push_str(".\r\n");
    text
}

/// One reply: its code and the capability words of each line.
struct Reply {
    code: u16,
    lines: Vec<String>,
}

fn temporary(class: &str) -> Outcome {
    Outcome::Temporary(class.into())
}

/// The reply classified: `ok` codes pass, 4xx is temporary, 5xx permanent, anything else a
/// protocol error (temporary).
fn expect(reply: Reply, ok: &[u16]) -> std::result::Result<Reply, Outcome> {
    match reply.code {
        code if ok.contains(&code) => Ok(reply),
        code @ 400..=499 => Err(Outcome::Temporary(format!("smtp {code}"))),
        code @ 500..=599 => Err(Outcome::Permanent(format!("smtp {code}"))),
        _ => Err(temporary("protocol")),
    }
}

/// One SMTP conversation over `S` (TLS in production, plain TCP in tests).
pub(crate) struct Wire<S> {
    stream: BufReader<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Wire<S> {
    pub(crate) fn new(stream: S) -> Self {
        Self {
            stream: BufReader::new(stream),
        }
    }

    async fn reply(&mut self) -> std::result::Result<Reply, Outcome> {
        let mut lines = Vec::new();
        loop {
            let mut line = Vec::new();
            let read = timeout(
                STEP,
                (&mut self.stream)
                    .take(MAX_LINE)
                    .read_until(b'\n', &mut line),
            )
            .await
            .map_err(|_| temporary("timeout"))?
            .map_err(|_| temporary("connect"))?;
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            let code = text.get(..3).and_then(|code| code.parse::<u16>().ok());
            let (Some(code), true) = (code, read > 0 && lines.len() < MAX_REPLY_LINES) else {
                return Err(temporary("protocol"));
            };
            lines.push(text.get(4..).unwrap_or_default().to_ascii_uppercase());
            if text.as_bytes().get(3) != Some(&b'-') {
                return Ok(Reply { code, lines });
            }
        }
    }

    async fn command(&mut self, line: &str, ok: &[u16]) -> std::result::Result<Reply, Outcome> {
        self.write(&format!("{line}\r\n")).await?;
        expect(self.reply().await?, ok)
    }

    async fn write(&mut self, text: &str) -> std::result::Result<(), Outcome> {
        let stream = self.stream.get_mut();
        timeout(STEP, async {
            stream.write_all(text.as_bytes()).await?;
            stream.flush().await
        })
        .await
        .map_err(|_| temporary("timeout"))?
        .map_err(|_| temporary("connect"))
    }

    /// Everything after the greeting: `EHLO`, `AUTH PLAIN`, the envelope, the data, `QUIT`.
    pub(crate) async fn deliver(
        &mut self,
        ehlo: &str,
        username: &str,
        password: &str,
        from: &str,
        to: &str,
        data: &str,
    ) -> Outcome {
        match self
            .deliver_steps(ehlo, username, password, from, to, data)
            .await
        {
            Ok(()) => Outcome::Sent,
            Err(outcome) => outcome,
        }
    }

    async fn deliver_steps(
        &mut self,
        ehlo: &str,
        username: &str,
        password: &str,
        from: &str,
        to: &str,
        data: &str,
    ) -> std::result::Result<(), Outcome> {
        let hello = self.command(&format!("EHLO {ehlo}"), &[250]).await?;
        let plain = hello.lines.iter().any(|line| {
            line.strip_prefix("AUTH")
                .is_some_and(|methods| methods.split([' ', '=']).any(|method| method == "PLAIN"))
        });
        if !plain {
            return Err(Outcome::Permanent("auth".into()));
        }
        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("\0{username}\0{password}"));
        self.command(&format!("AUTH PLAIN {token}"), &[235]).await?;
        self.command(&format!("MAIL FROM:<{from}>"), &[250]).await?;
        self.command(&format!("RCPT TO:<{to}>"), &[250, 251])
            .await?;
        self.command("DATA", &[354]).await?;
        self.write(data).await?;
        expect(self.reply().await?, &[250])?;
        // The mail is accepted; a failed QUIT changes nothing.
        let _ = self.command("QUIT", &[221]).await;
        Ok(())
    }

    /// The server's opening line.
    pub(crate) async fn greeting(&mut self) -> std::result::Result<(), Outcome> {
        expect(self.reply().await?, &[220]).map(|_| ())
    }
}

fn connector() -> Result<TlsConnector> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

async fn connect(host: &str, port: u16) -> std::result::Result<TcpStream, Outcome> {
    let addresses: Vec<SocketAddr> = timeout(STEP, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| temporary("timeout"))?
        .map_err(|_| temporary("dns"))?
        .filter(|address| is_public(address.ip()))
        .collect();
    if addresses.is_empty() {
        return Err(Outcome::Permanent("address".into()));
    }
    for address in addresses {
        if let Ok(Ok(stream)) = timeout(STEP, TcpStream::connect(address)).await {
            return Ok(stream);
        }
    }
    Err(temporary("connect"))
}

/// Deliver `message` through the configured submission server.
pub async fn send(settings: &Settings, password: &str, message: &Message, now: i64) -> Outcome {
    if !super::valid_address(&message.to)
        || !message
            .subject
            .bytes()
            .all(|byte| (b' '..=b'~').contains(&byte))
    {
        return Outcome::Permanent("message".into());
    }
    match timeout(TOTAL, send_steps(settings, password, message, now)).await {
        Ok(Ok(outcome)) | Ok(Err(outcome)) => outcome,
        Err(_) => temporary("timeout"),
    }
}

async fn send_steps(
    settings: &Settings,
    password: &str,
    message: &Message,
    now: i64,
) -> std::result::Result<Outcome, Outcome> {
    let name = ServerName::try_from(settings.host.clone())
        .map_err(|_| Outcome::Permanent("address".into()))?;
    let connector = connector().map_err(|_| temporary("tls"))?;
    let ehlo = settings
        .app_url
        .trim_start_matches("https://")
        .split(':')
        .next()
        .unwrap_or("localhost")
        .to_owned();
    let data = format(settings, message, now);
    let stream = connect(&settings.host, settings.port).await?;
    let stream = match settings.tls {
        Tls::Implicit => stream,
        Tls::StartTls => {
            let mut wire = Wire::new(stream);
            wire.greeting().await?;
            let hello = wire.command(&format!("EHLO {ehlo}"), &[250]).await?;
            if !hello.lines.iter().any(|line| line == "STARTTLS") {
                return Err(Outcome::Permanent("starttls".into()));
            }
            wire.command("STARTTLS", &[220]).await?;
            // Bytes sent before the handshake would be read as if they came over TLS.
            if !wire.stream.buffer().is_empty() {
                return Err(temporary("protocol"));
            }
            wire.stream.into_inner()
        }
    };
    let tls = timeout(STEP, connector.connect(name, stream))
        .await
        .map_err(|_| temporary("timeout"))?
        .map_err(|_| temporary("tls"))?;
    let mut wire = Wire::new(tls);
    if settings.tls == Tls::Implicit {
        wire.greeting().await?;
    }
    Ok(wire
        .deliver(
            &ehlo,
            &settings.username,
            password,
            &settings.from_address,
            &message.to,
            &data,
        )
        .await)
}
