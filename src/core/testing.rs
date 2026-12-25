use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    process::{ExitStatus, Output},
    sync::Mutex,
    thread,
};

use super::{runner::Cmd, *};

pub(crate) const SECRET: &str = "test-secret";
pub(crate) const UNIT: &str = "tabby-mihomo-test";
pub(crate) const MIHOMO: &str = r#"{"version":"v1.19.33","meta":true}"#;
/// What the stand-in controller says to `GET /configs`: a mihomo's, with
/// its mixed port at 17890.
const CONFIGS: &str = include_str!("../../tests/fixtures/mihomo_configs.json");

pub(crate) fn scratch(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("tabby-{}-core-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// An older store with an auto-updating URL, but no timer or preference.
pub(crate) fn existing_url(dir: &Path) {
    files::write_private(
        &dir.join("core/subscriptions.toml"),
        &format!(
            "[[subscription]]\nid = \"old\"\nname = \"old\"\nkind = \"url\"\n\
             source = \"http://127.0.0.1:1/sub\"\nupdated_at = {}\n",
            jiff::Timestamp::now().as_second(),
        ),
    )
    .unwrap();
}

pub(crate) fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Generates a classic age identity and its serialized secret key for tests.
// X25519 generation is deprecated upstream, but tabby reads existing X25519 subscriptions.
#[allow(deprecated)]
pub(crate) fn age_pair() -> (String, age::x25519::Identity) {
    use age::secrecy::ExposeSecret;

    let identity = age::x25519::Identity::generate();
    (identity.to_string().expose_secret().to_owned(), identity)
}

pub(crate) fn answer(code: i32, stdout: &str) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: vec![],
    }
}

pub(crate) type Script = Box<dyn Fn(&Cmd) -> Output + Send + Sync>;

/// A runner that records every command and lets the test answer for it.
pub(crate) struct Recorder {
    calls: Mutex<Vec<Cmd>>,
    script: Script,
    /// Programs this machine does not have.
    missing: Mutex<Vec<String>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recorder")
    }
}

impl Runner for Arc<Recorder> {
    fn run(&self, cmd: &Cmd) -> io::Result<Output> {
        self.calls.lock().unwrap().push(cmd.clone());
        if self.missing.lock().unwrap().contains(&cmd.program) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        Ok((self.script)(cmd))
    }

    fn run_interactive(&self, cmd: &Cmd) -> io::Result<ExitStatus> {
        self.run(cmd).map(|output| output.status)
    }
}

impl Recorder {
    pub(crate) fn new(script: impl Fn(&Cmd) -> Output + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(vec![]),
            script: Box::new(script),
            missing: Mutex::new(vec![]),
        })
    }

    /// This machine does not have `program`: running it is not found.
    pub(crate) fn without(self: Arc<Self>, program: &str) -> Arc<Self> {
        self.missing.lock().unwrap().push(program.to_owned());
        self
    }

    pub(crate) fn calls(&self) -> Vec<Cmd> {
        self.calls.lock().unwrap().clone()
    }

    /// The commands that ran `program`, as `arg arg …`.
    pub(crate) fn runs(&self, program: &str) -> Vec<String> {
        self.calls()
            .iter()
            .filter(|cmd| cmd.program == program)
            .map(|cmd| cmd.args.join(" "))
            .collect()
    }
}

/// A managed core in `dir` with the controller on `port`, run through
/// `recorder`, its kernel the user's own script in `dir`. With `systemd`, a
/// user manager is there.
pub(crate) fn core_at(
    dir: &Path,
    port: u16,
    recorder: &Arc<Recorder>,
    systemd: bool,
) -> ManagedCore {
    core_in(dir, port, recorder, systemd, true)
}

/// Like [`core_at`], on a machine where `dir` is on a `nosuid` mount.
pub(crate) fn core_on_nosuid_mount(dir: &Path, port: u16, recorder: &Arc<Recorder>) -> ManagedCore {
    let core = core_at(dir, port, recorder, true);
    // The kernel's path is resolved before it is looked up: on macOS the
    // temporary directory is under a link (`/var` is `/private/var`).
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    let line = format!(
        "40 1 8:1 / {} rw,nosuid,nodev - ext4 /dev/sda1 rw\n",
        real.display()
    );
    fs::write(dir.join("mountinfo"), line).unwrap();
    core
}

/// Like [`core_at`], but with no `[core].binary`: the kernel is the one
/// tabby downloads, which is not there yet.
pub(crate) fn core_without_binary(dir: &Path, port: u16, recorder: &Arc<Recorder>) -> ManagedCore {
    core_in(dir, port, recorder, false, false)
}

fn core_in(
    dir: &Path,
    port: u16,
    recorder: &Arc<Recorder>,
    systemd: bool,
    user_binary: bool,
) -> ManagedCore {
    let state = State {
        port,
        secret: SECRET.to_owned(),
        unit: UNIT.to_owned(),
        pid: None,
        pid_start: None,
    };
    let root = dir.join("core");
    fs::create_dir_all(&root).unwrap();
    state.save(&root.join("state.toml")).unwrap();
    let runtime = dir.join("run");
    if systemd {
        fs::create_dir_all(runtime.join("systemd")).unwrap();
        fs::write(runtime.join("systemd/private"), "").unwrap();
    }
    let binary = dir.join(Kernel::default().name());
    fs::write(&binary, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    let mut core = ManagedCore::with(
        Kernel::default(),
        user_binary.then_some(binary),
        dir,
        Arc::new(Arc::clone(recorder)),
        Some(runtime),
    )
    .unwrap();
    // The mounts of the machine the tests run on are not what they are about.
    core.mountinfo = dir.join("mountinfo");
    // Nor the units of whoever runs them.
    core.unit_dir = Some(dir.join("units"));
    // Nor the desktop of whoever runs them.
    core.desktop = None;
    // Nor their system: a test that runs real processes says so.
    core.os = crate::os::Os::Linux;
    core.timing = Timing {
        ready: Duration::from_secs(3),
        poll: Duration::from_millis(20),
        stop_grace: Duration::from_secs(2),
        fetch_idle: Duration::from_secs(5),
        fetch_pause: Duration::ZERO,
    };
    core
}

/// What the stand-in controller says to `GET /version`.
#[derive(Clone, Copy)]
pub(crate) enum Reply {
    Mihomo,
    /// Not the secret's owner.
    Rejects,
    /// An HTTP server that is not a kernel.
    Other,
}

/// Starts a controller on `port` in a thread of its own, after `delay`. With
/// none, it is listening when this returns, not whenever the thread gets to
/// it.
pub(crate) fn serve(port: u16, reply: Reply, delay: Duration) {
    let accept = move |listener: TcpListener| {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            thread::spawn(move || respond(stream, reply, port));
        }
    };
    if delay.is_zero() {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        thread::spawn(move || accept(listener));
    } else {
        thread::spawn(move || {
            thread::sleep(delay);
            accept(TcpListener::bind(("127.0.0.1", port)).unwrap());
        });
    }
}

/// The request lines every stand-in controller was sent, by port.
static REQUESTS: Mutex<Vec<(u16, String)>> = Mutex::new(Vec::new());

/// What the stand-in controller on `port` was asked, as `METHOD /path`.
pub(crate) fn requests_to(port: u16) -> Vec<String> {
    REQUESTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(at, _)| *at == port)
        .map(|(_, line)| line.clone())
        .collect()
}

pub(crate) fn respond(stream: TcpStream, reply: Reply, port: u16) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut authorized = false;
    let mut first = true;
    let mut request = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if std::mem::take(&mut first) {
            let parts: Vec<&str> = line.split_whitespace().take(2).collect();
            request = parts.join(" ");
            REQUESTS.lock().unwrap().push((port, request.clone()));
        }
        authorized |= line
            .to_lowercase()
            .starts_with(&format!("authorization: bearer {SECRET}"));
    }
    let configs = request.starts_with("GET /configs");
    let (status, body) = match reply {
        Reply::Mihomo if authorized && configs => ("200 OK", CONFIGS),
        Reply::Mihomo if authorized => ("200 OK", MIHOMO),
        Reply::Mihomo | Reply::Rejects => ("401 Unauthorized", r#"{"message":"Unauthorized"}"#),
        Reply::Other => ("200 OK", "<html>hello</html>"),
    };
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A user manager that has the unit in `state` and starts it when asked;
/// the kernel then answers on `port` after `delay`.
pub(crate) fn systemd(port: u16, delay: Duration) -> Arc<Recorder> {
    let active = Arc::new(Mutex::new("inactive".to_owned()));
    Recorder::new(move |cmd| match (cmd.program.as_str(), cmd.args.get(1)) {
        ("systemd-run", _) => {
            serve(port, Reply::Mihomo, delay);
            *active.lock().unwrap() = "active".to_owned();
            answer(0, "")
        }
        ("systemctl", Some(verb)) if verb == "is-active" => {
            let state = active.lock().unwrap().clone();
            answer(if state == "active" { 0 } else { 3 }, &format!("{state}\n"))
        }
        _ => answer(0, ""),
    })
}

/// `core` on the desktop that `XDG_CURRENT_DESKTOP` of `current` names.
pub(crate) fn on_desktop(mut core: ManagedCore, current: &str) -> ManagedCore {
    core.desktop = super::sysproxy::Desktop::detect(current);
    core
}

/// What `systemctl --user` was asked, without the `--user`, one string each.
pub(crate) fn units_of(recorder: &Recorder) -> Vec<String> {
    recorder
        .calls()
        .iter()
        .filter(|cmd| cmd.program == "systemctl")
        .map(|cmd| cmd.args[1..].join(" "))
        .collect()
}

pub(crate) const TAG: &str = "v1.2.3";
pub(crate) const ASSET: &str = "mahoro-linux-amd64-v1-musl-v1.2.3.gz";
pub(crate) const MIHOMO_ASSET: &str = "mihomo-linux-amd64-v1-v1.2.3.gz";
pub(crate) const KERNEL: &[u8] = b"#!/bin/sh\necho kernel\n";

pub(crate) fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// A release server: the API lists [`ASSET`] of [`TAG`] with `digest`, and
/// the download serves `served`.
pub(crate) async fn release_server(
    digest: Option<String>,
    served: Vec<u8>,
) -> wiremock::MockServer {
    release_server_for(Kernel::default(), digest, served).await
}

/// Like [`release_server`], serving releases for `kernel`.
pub(crate) async fn release_server_for(
    kernel: Kernel,
    digest: Option<String>,
    served: Vec<u8>,
) -> wiremock::MockServer {
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path},
    };
    let mock = wiremock::MockServer::start().await;
    let asset = match kernel {
        Kernel::Mahoro => ASSET,
        Kernel::Mihomo => MIHOMO_ASSET,
    };
    let release = serde_json::json!({
        "tag_name": TAG,
        "assets": [{
            "name": asset,
            "browser_download_url": format!("{}/dl/{asset}", mock.uri()),
            "digest": digest,
        }],
    });
    Mock::given(method("GET"))
        .and(path(super::install::latest_path(kernel)))
        .respond_with(ResponseTemplate::new(200).set_body_json(release))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/dl/{asset}")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(served))
        .mount(&mock)
        .await;
    mock
}

/// A managed core under a user manager with no kernel of its own and none
/// downloaded, looking releases up at `release_api` as an x86-64 machine.
pub(crate) fn core_downloading(
    dir: &Path,
    port: u16,
    recorder: &Arc<Recorder>,
    release_api: &str,
) -> ManagedCore {
    let mut core = core_in(dir, port, recorder, true, false);
    core.release_api = release_api.to_owned();
    core.target = Target {
        os: crate::os::Os::Linux,
        arch: "x86_64".to_owned(),
        flags: vec![],
        translated: false,
    };
    core
}
