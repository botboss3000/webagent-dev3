//! A pretend billing program: the listening side of the connection, as a test plays it.
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixListener;

/// How long the app may take for anything a test waits for.
pub(super) const PATIENCE: Duration = Duration::from_secs(40);

pub(super) async fn soon<T>(what: &str, wanted: impl std::future::Future<Output = T>) -> T {
    match tokio::time::timeout(PATIENCE, wanted).await {
        Ok(got) => got,
        Err(_) => panic!("nothing came: {what}"),
    }
}

/// The socket the app connects to; dropping it is a billing program that does not run.
pub(crate) struct Pretend {
    path: PathBuf,
    listener: UnixListener,
}

impl Pretend {
    pub fn bind(path: &Path) -> Self {
        let _ = std::fs::remove_file(path);
        Self {
            path: path.to_owned(),
            listener: UnixListener::bind(path).unwrap(),
        }
    }

    pub async fn accept(&self) -> Conn {
        let (stream, _) = soon("a connection", self.listener.accept()).await.unwrap();
        let (read, write) = stream.into_split();
        Conn {
            lines: BufReader::new(read),
            line: Vec::new(),
            write,
            requests: VecDeque::new(),
            answers: HashMap::new(),
            asked: 0,
            hints: 0,
        }
    }

    /// Whether the app connects within `time`.
    pub async fn connects_within(&self, time: Duration) -> bool {
        tokio::time::timeout(time, self.listener.accept())
            .await
            .is_ok()
    }
}

impl Drop for Pretend {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) struct Conn {
    lines: BufReader<OwnedReadHalf>,
    /// The start of a line whose rest has not come yet.
    line: Vec<u8>,
    write: OwnedWriteHalf,
    requests: VecDeque<Value>,
    answers: HashMap<String, Value>,
    asked: usize,
    /// `usage_ready` messages that were answered without a test asking for them.
    pub hints: usize,
}

impl Conn {
    /// Reads one line into the requests or the answers; false: the app closed the connection.
    async fn read(&mut self) -> bool {
        let read = self.lines.read_until(b'\n', &mut self.line).await;
        if read.unwrap_or(0) == 0 {
            return false;
        }
        let mut line = std::mem::take(&mut self.line);
        assert!(line.len() <= 65_536, "a line of {} bytes", line.len());
        assert_eq!(line.pop(), Some(b'\n'), "half a line");
        let message: Value = serde_json::from_slice(&line).unwrap();
        for list in ["accounts", "rows"] {
            if message[list].as_array().is_some_and(|list| list.len() > 1) {
                assert!(line.len() <= 48_000, "{list}: {} bytes", line.len());
            }
        }
        assert_eq!(message["v"], 2);
        match message["re"].as_str() {
            Some(re) => {
                let known = self.answers.insert(re.to_owned(), message.clone());
                assert_eq!(known, None, "answered twice");
            }
            None => self.requests.push_back(message),
        }
        true
    }

    /// The app's next request, which must be of type `kind`. Hints about new calls come by the
    /// clock, so one that is not wanted is only answered.
    pub async fn expect(&mut self, kind: &str) -> Value {
        soon(kind, async {
            loop {
                while let Some(request) = self.requests.pop_front() {
                    if request["type"] == kind {
                        return request;
                    }
                    assert_eq!(request["type"], "usage_ready", "waiting for {kind}");
                    self.hints += 1;
                    self.reply(&request, json!({"ok":true})).await;
                }
                assert!(self.read().await, "closed while waiting for {kind}");
            }
        })
        .await
    }

    /// The app's next request of any type; `None`: it closed the connection instead.
    pub async fn next(&mut self) -> Option<Value> {
        soon("a request or the end", async {
            while self.requests.is_empty() && self.read().await {}
        })
        .await;
        self.requests.pop_front()
    }

    /// Sends `line` as it is.
    pub async fn send(&mut self, line: &Value) {
        self.raw(format!("{line}\n").as_bytes()).await;
    }

    pub async fn raw(&mut self, bytes: &[u8]) {
        self.write.write_all(bytes).await.unwrap();
    }

    /// Asks up to `most` times without reading an answer; how often before the app hung up.
    pub async fn flood(&mut self, most: usize) -> usize {
        for sent in 0..most {
            let line = json!({"v":2,"id":format!("f{sent}"),"type":"read_usage","after":-1});
            let line = format!("{line}\n");
            let written = soon("room for a line", self.write.write_all(line.as_bytes()));
            if written.await.is_err() {
                return sent;
            }
        }
        most
    }

    /// Answers `request` with `fields`, which hold `ok`.
    pub async fn reply(&mut self, request: &Value, fields: Value) {
        let mut line = fields;
        line["v"] = json!(2);
        line["re"] = request["id"].clone();
        self.send(&line).await;
    }

    /// The app's answer to the request `id`.
    pub async fn answer(&mut self, id: &str) -> Value {
        soon("an answer", async {
            loop {
                if let Some(answer) = self.answers.remove(id) {
                    return answer;
                }
                assert!(self.read().await, "closed while waiting for an answer");
            }
        })
        .await
    }

    /// Sends the request `line` and returns the app's answer.
    pub async fn ask(&mut self, line: &Value) -> Value {
        self.send(line).await;
        self.answer(line["id"].as_str().unwrap()).await
    }

    /// Sends the request of type `kind` with `fields`; the answer without `v` and `re`.
    pub async fn request(&mut self, kind: &str, fields: Value) -> Value {
        self.asked += 1;
        let mut line = fields;
        line["v"] = json!(2);
        line["id"] = json!(format!("t{}", self.asked));
        line["type"] = json!(kind);
        let mut answer = self.ask(&line).await;
        let answer = answer.as_object_mut().unwrap();
        answer.remove("v");
        answer.remove("re");
        Value::Object(answer.clone())
    }

    /// Waits until the app closes the connection.
    pub async fn closed(&mut self) {
        soon("the end of the connection", async {
            while self.read().await {}
        })
        .await;
    }

    /// Nothing but hints may come within `time`.
    pub async fn quiet(&mut self, time: Duration) {
        let end = tokio::time::Instant::now() + time;
        loop {
            while let Some(request) = self.requests.pop_front() {
                assert_eq!(request["type"], "usage_ready");
                self.hints += 1;
                self.reply(&request, json!({"ok":true})).await;
            }
            match tokio::time::timeout_at(end, self.read()).await {
                Ok(open) => assert!(open, "the connection ended"),
                Err(_) => return,
            }
        }
    }
}
