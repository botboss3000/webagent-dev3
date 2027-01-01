//! Live preview on the app's side (docs/live-preview.md): which merged copy of the open page
//! edits a signed-in administrator's browser sees. The build broker writes the copies and
//! `state.json`; this reads them. Without that folder (production, tests) nobody sees one.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use webagent_configuration::live;

const STATE_LIMIT: u64 = 4 * 1024 * 1024;
/// A copy counts as out of date once it has missed an edit, or its writer has been silent, for
/// this long; the broker rewrites the state at least every 15 seconds.
const LATE_SECONDS: u64 = 60;

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct State {
    checked_at: u64,
    behind_since: Option<f64>,
    /// Account to view, for administrators who switched the preview on.
    admins: HashMap<String, String>,
    /// [`session_mark`] of a browser's sign-in to the one-task view it opened.
    sessions: HashMap<String, Session>,
    views: HashMap<String, View>,
}

#[derive(Clone, Deserialize)]
struct Session {
    view: String,
    until: u64,
}

#[derive(Clone, Deserialize)]
struct View {
    build: String,
    #[serde(default)]
    groups: Vec<Group>,
    /// Files that show the release because a task's draft no longer fits it.
    #[serde(default)]
    misfits: Vec<Misfit>,
}

/// The files of one task that changed the same lines as a later release.
#[derive(Clone, Deserialize, Serialize)]
struct Misfit {
    task_id: String,
    files: Vec<String>,
}

/// Tasks of which only one is shown: they changed the same lines, or are versions of one thing.
#[derive(Clone, Deserialize, Serialize)]
struct Group {
    id: String,
    kind: String,
    #[serde(default)]
    name: Option<String>,
    members: Vec<Member>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Member {
    key: String,
    task_id: String,
    #[serde(default)]
    version: Option<String>,
    shown: bool,
}

/// What one browser sees instead of the release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    view: String,
    /// One task's own view, opened for this browser; else the administrator's combination.
    pub own: bool,
}

/// The folder the broker writes, beside the served release (`assets/current/v3/web`).
pub fn folder() -> Option<PathBuf> {
    let web = crate::pages::release_web_root();
    Some(web.ancestors().nth(3)?.join("live-preview"))
}

/// The broker's current state; an empty one when there is none.
pub fn state(folder: &Path) -> State {
    live::parsed_from(
        &[folder.to_path_buf()],
        "state.json",
        STATE_LIMIT,
        |bytes| Ok(serde_json::from_slice::<State>(bytes)?),
    )
    .unwrap_or_default()
}

/// What an agent that checks its draft in the browser sign-in `mark` has to know: the files it sees
/// as released, and the way on. `None` when the whole draft shows.
pub fn left_out(mark: &str) -> Option<Value> {
    let files = state(&folder()?).unfit_files(mark);
    (!files.is_empty()).then(|| json!({"files":files,"why":LEFT_OUT}))
}
const LEFT_OUT: &str = "A later release changed the same lines, so these files show the release, not \
    the draft. Redo the edits to them on the current source, then navigate with preview_task again.";

/// How the broker knows a browser's sign-in: never the sign-in itself, nor its stored digest.
pub fn session_mark(token: &str) -> String {
    webagent_configuration::digest(&json!(["live preview", token]))
}

/// A folder name the broker makes (view or copy).
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl State {
    /// Whether anybody sees a preview, so an ordinary request needs no account look-up.
    pub fn idle(&self) -> bool {
        self.admins.is_empty() && self.sessions.is_empty()
    }

    /// The one-task view opened for the browser sign-in `mark`.
    pub fn own_view(&self, mark: &str, now: u64) -> Option<Seen> {
        self.sessions
            .get(mark)
            .filter(|session| session.until > now)
            .map(|session| Seen {
                view: session.view.clone(),
                own: true,
            })
    }

    /// The files that the one-task view of the browser sign-in `mark` shows as released, because a
    /// later release changed the same lines: the task's own and those of the task it is stacked on.
    pub fn unfit_files(&self, mark: &str) -> Vec<String> {
        let view = self
            .sessions
            .get(mark)
            .and_then(|session| self.views.get(&session.view));
        let misfits = view.map(|view| view.misfits.as_slice()).unwrap_or_default();
        misfits
            .iter()
            .flat_map(|misfit| misfit.files.clone())
            .collect()
    }

    /// The combination of administrator `user_id`, while they have the preview on.
    pub fn combined_view(&self, user_id: &str) -> Option<Seen> {
        self.admins.get(user_id).map(|view| Seen {
            view: view.clone(),
            own: false,
        })
    }

    /// The folder of the current copy (`web/` and changed `config/web/` files), once it is made.
    pub fn copy(&self, folder: &Path, seen: &Seen) -> Option<PathBuf> {
        let build = &self.views.get(&seen.view)?.build;
        if !plain(&seen.view) || !plain(build) {
            return None;
        }
        let copy = folder.join("views").join(&seen.view).join(build);
        copy.join("web").is_dir().then_some(copy)
    }

    /// What the bar on the page needs: groups to choose in, and for how many minutes the copy is
    /// out of date. A sleeping broker has nothing to do, so its silence is not lateness.
    pub fn bar(&self, seen: &Seen, now: u64, asleep: bool) -> Value {
        let view = self.views.get(&seen.view);
        let since = |at: u64| (now.saturating_sub(at) > LATE_SECONDS).then(|| now - at);
        let late = self
            .behind_since
            .and_then(|at| since(at as u64))
            .into_iter()
            .chain((!asleep).then(|| since(self.checked_at)).flatten())
            .max();
        json!({"on":true,"own":seen.own,"build":view.map(|view| &view.build),
            "groups":view.map(|view| view.groups.as_slice()).unwrap_or_default(),
            "misfits":view.map(|view| view.misfits.as_slice()).unwrap_or_default(),
            "outdated_minutes":late.map(|seconds| (seconds / 60).max(1))})
    }
}

tokio::task_local! {
    /// The copy whose page settings the current request reads before the live ones.
    static COPY: PathBuf;
}

/// Runs `work` reading page settings (`config/web/`) from `copy` first.
pub async fn with_settings<F: std::future::Future>(copy: PathBuf, work: F) -> F::Output {
    COPY.scope(copy, work).await
}

/// The previewed copy's page settings file, inside [`with_settings`] and when a task changed it.
#[must_use]
pub fn previewed_setting(relative: &str) -> Option<Vec<u8>> {
    let plain_path = relative
        .split('/')
        .all(|part| !matches!(part, "" | "." | ".."));
    let file = COPY.try_with(|copy| copy.join(relative)).ok()?;
    std::fs::read(file).ok().filter(|_| plain_path)
}

/// A page settings file: the previewed copy's inside [`with_settings`], else the live one.
pub fn read_setting(relative: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
    previewed_setting(relative).map_or_else(|| live::read(relative, limit, |_| Ok(())), Ok)
}

/// The files of a page settings folder, with those only the previewed copy has.
pub fn list_settings(relative: &str) -> anyhow::Result<Vec<String>> {
    let mut names = live::list(relative)?;
    let previewed = COPY.try_with(|copy| std::fs::read_dir(copy.join(relative)));
    for entry in previewed.into_iter().flatten().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|kind| kind.is_file()) && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// The tags that load the preview's bar. Its files always come from the release and need no
/// other file, so a page edit that breaks the page cannot take the way out along.
pub const BAR_FOLDER: &str = "/web/live-preview/";
pub fn with_bar(html: &str) -> String {
    html.replacen(
        "</head>",
        "<link rel=\"stylesheet\" href=\"/web/live-preview/bar.css\">\n\
         <script type=\"module\" src=\"/web/live-preview/bar.js\"></script>\n</head>",
        1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, State) {
        let folder = tempfile::tempdir().unwrap();
        for copy in ["views/admin-a/b1/web", "views/admin-a/b1/config/web/chat"] {
            std::fs::create_dir_all(folder.path().join(copy)).unwrap();
        }
        let state = json!({"schema":1,"checked_at":1000,"behind_since":null,"built_at":990.5,
            "admins":{"ann":"admin-a"},
            "sessions":{session_mark("sign-in"):{"view":"task-t","until":1500}},
            "views":{"admin-a":{"build":"b1","groups":[{"id":"g","kind":"conflict","members":[
                {"key":"k1","task_id":"one","state":"queued","shown":true},
                {"key":"k2","task_id":"two","state":"editing","shown":false}],"files":["web/a.js"]}]}}});
        std::fs::write(folder.path().join("state.json"), state.to_string()).unwrap();
        let state = super::state(folder.path());
        (folder, state)
    }

    #[test]
    fn each_browser_sees_its_own_view_or_none() {
        let (folder, state) = fixture();
        assert!(!state.idle());
        let ann = state.combined_view("ann").unwrap();
        assert!(!ann.own);
        assert_eq!(
            state.copy(folder.path(), &ann),
            Some(folder.path().join("views/admin-a/b1"))
        );
        assert!(state.combined_view("bob").is_none());
        let own = state.own_view(&session_mark("sign-in"), 1499).unwrap();
        assert!(own.own && state.copy(folder.path(), &own).is_none());
        assert!(state.own_view(&session_mark("sign-in"), 1500).is_none());
        assert!(state.own_view("sign-in", 1499).is_none());
        assert!(super::state(&folder.path().join("missing")).idle());
    }

    #[test]
    fn a_view_or_copy_name_never_leaves_the_folder() {
        let (folder, mut state) = fixture();
        std::fs::create_dir_all(folder.path().join("web")).unwrap();
        state.views.get_mut("admin-a").unwrap().build = "../..".into();
        let ann = state.combined_view("ann").unwrap();
        assert!(state.copy(folder.path(), &ann).is_none());
    }

    #[test]
    fn the_bar_tells_groups_and_lateness() {
        let (_folder, mut state) = fixture();
        let ann = state.combined_view("ann").unwrap();
        let bar = state.bar(&ann, 1010, false);
        assert_eq!(bar["groups"][0]["members"][1]["task_id"], "two");
        assert!(bar["outdated_minutes"].is_null());
        // A silent broker is late, a sleeping one is not; a missed edit is late either way.
        assert_eq!(state.bar(&ann, 1200, false)["outdated_minutes"], 3);
        assert!(state.bar(&ann, 1200, true)["outdated_minutes"].is_null());
        state.behind_since = Some(700.5);
        assert_eq!(state.bar(&ann, 1000, true)["outdated_minutes"], 5);
    }

    #[test]
    fn files_that_no_longer_fit_are_named_in_the_bar_and_for_the_agent() {
        let (_folder, mut state) = fixture();
        let view: View = serde_json::from_value(json!({"build":"b2",
            "misfits":[{"task_id":"mine","files":["web/a.js"]},{"task_id":"below","files":["web/b.js"]}]}))
        .unwrap();
        state.views.insert("task-t".into(), view);
        let own = state.own_view(&session_mark("sign-in"), 1499).unwrap();
        assert_eq!(
            state.bar(&own, 1010, false)["misfits"][0]["files"][0],
            "web/a.js"
        );
        assert_eq!(
            state.unfit_files(&session_mark("sign-in")),
            ["web/a.js", "web/b.js"]
        );
        assert!(state.unfit_files(&session_mark("another")).is_empty());
        let ann = state.combined_view("ann").unwrap();
        assert_eq!(state.bar(&ann, 1010, false)["misfits"], json!([]));
    }

    #[tokio::test]
    async fn previewed_page_settings_are_read_only_inside_the_request() {
        let (folder, _) = fixture();
        let copy = folder.path().join("views/admin-a/b1");
        std::fs::write(copy.join("config/web/styles.json"), "{\"previewed\":1}").unwrap();
        std::fs::write(copy.join("config/web/chat/only-here.json"), "{}").unwrap();
        let read = || read_setting("config/web/styles.json", 1 << 20).unwrap();
        let list = || list_settings("config/web/chat").unwrap();
        let live = read();
        with_settings(copy, async {
            assert_eq!(read(), b"{\"previewed\":1}");
            assert!(list().contains(&"only-here.json".to_owned()));
            assert!(read_setting("config/web/../web/styles.json", 1 << 20).is_err());
        })
        .await;
        assert_eq!(read(), live);
        assert!(!list().contains(&"only-here.json".to_owned()));
    }

    #[test]
    fn the_bar_is_added_once_to_the_head() {
        let html = with_bar("<head><title>x</title></head><body></head></body>");
        assert_eq!(html.matches("bar.js").count(), 1);
        assert!(html.find("bar.js") < html.find("<body>"));
    }
}
