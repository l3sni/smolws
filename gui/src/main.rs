// SPDX-License-Identifier: GPL-3.0-or-later
//! smolws-gui: a small native desktop UI for smolws, built with iced.
//!
//! Every action shells out to the `smolws` CLI (override with SMOLWS_BIN), so the window can
//! never disagree with the terminal. Port forwards started here are child processes of the app.
//!
//! The app lives in the system tray (StatusNotifierItem over D-Bus, via ksni): closing the
//! window only hides it, forwards keep running; tray "Quit" stops them and exits. Without a
//! tray host, closing the window quits. `--hidden` starts in the tray (for autostart).

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream};
use iced::{Size, Subscription, Task, window};
use ksni::TrayMethods;
use serde::Deserialize;

mod ui;

fn main() -> iced::Result {
    let app = iced::daemon(App::boot, App::update, App::view)
        .title("smolws")
        .theme(|_: &App, _| ui::theme())
        .default_font(ui::SANS)
        .subscription(App::subscription);
    ui::FONTS.iter().fold(app, |app, f| app.font(*f)).run()
}

// ---------- tray ----------

struct Tray {
    out: mpsc::Sender<Message>,
}

impl Tray {
    fn send(&mut self, m: Message) {
        let _ = self.out.try_send(m);
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "smolws-gui".into()
    }
    fn title(&self) -> String {
        "smolws".into()
    }
    fn icon_name(&self) -> String {
        "computer".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "smolws".into(),
            ..Default::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(Message::ToggleWindow);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "Show smolws".into(),
                icon_name: "window-new".into(),
                activate: Box::new(|t: &mut Self| t.send(Message::ShowWindow)),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit (stops forwards)".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| t.send(Message::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Registers the tray icon and forwards its clicks into iced for as long as the app runs.
fn tray_events() -> impl Stream<Item = Message> {
    iced::stream::channel(16, async |mut out: mpsc::Sender<Message>| {
        match (Tray { out: out.clone() }).spawn().await {
            Ok(handle) => {
                let _ = out.send(Message::TrayReady(true)).await;
                std::future::pending::<()>().await;
                drop(handle);
            }
            Err(e) => {
                eprintln!("smolws-gui: no system tray ({e}); closing the window will quit");
                let _ = out.send(Message::TrayReady(false)).await;
            }
        }
    })
}

fn bin() -> String {
    std::env::var("SMOLWS_BIN").unwrap_or_else(|_| "smolws".into())
}

/// Terminal command that runs the words after it: SMOLWS_TERMINAL (e.g. "konsole -e",
/// "kitty", "gnome-terminal --"), else Debian's `x-terminal-emulator -e`.
fn terminal() -> Vec<String> {
    std::env::var("SMOLWS_TERMINAL")
        .ok()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "x-terminal-emulator -e".into())
        .split_whitespace()
        .map(String::from)
        .collect()
}

// ---------- smolws data ----------

#[derive(Debug, Clone)]
struct Vault {
    name: String,
    unlocked: bool,
    size: String,
    used: String,
    machines: Vec<Machine>,
    error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Machine {
    name: String,
    state: String,
    cpus: u32,
    memory_mib: u64,
    image: Option<String>,
    network: bool,
    auto_ports: Option<AutoPorts>,
    #[serde(skip)]
    stats: Option<Stats>,
}

impl Machine {
    fn running(&self) -> bool {
        self.state == "running"
    }
}

#[derive(Debug, Clone, Deserialize)]
struct AutoPorts {
    ports: Vec<Port>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Port {
    guest: u16,
    host: u16,
}

#[derive(Debug, Clone, Deserialize)]
struct Stats {
    cpu_percent: f32,
    memory: Mem,
}

#[derive(Debug, Clone, Deserialize)]
struct Mem {
    used_bytes: u64,
    total_bytes: u64,
}

/// Runs smolws; Ok(stdout+stderr) on success, Err(output) on a non-zero exit.
async fn smolws(args: Vec<String>, stdin: Option<String>) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new(bin())
        .args(&args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("{}: {e}", bin()))?;
    if let (Some(input), Some(mut w)) = (stdin, child.stdin.take()) {
        let _ = w.write_all(input.as_bytes()).await;
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(s)
    } else {
        if s.trim().is_empty() {
            s = out.status.to_string();
        }
        Err(s)
    }
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

async fn snapshot() -> Result<Vec<Vault>, String> {
    let out = smolws(args(&["vaults"]), None).await?;
    // VAULT STATE SIZE USED PATH
    let mut vaults: Vec<Vault> = out
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 4).then(|| Vault {
                name: f[0].into(),
                unlocked: f[1] == "unlocked",
                size: f[2].into(),
                used: f[3].into(),
                machines: Vec::new(),
                error: None,
            })
        })
        .collect();
    for v in vaults.iter_mut().filter(|v| v.unlocked) {
        let listed = smolws(args(&["-V", &v.name, "ls", "--json"]), None)
            .await
            .and_then(|s| serde_json::from_str::<Vec<Machine>>(&s).map_err(|e| e.to_string()));
        let mut machines = match listed {
            Ok(m) => m,
            Err(e) => {
                v.error = Some(e);
                continue;
            }
        };
        machines.sort_by(|a, b| a.name.cmp(&b.name));
        // `stats` samples for ~0.5 s; sample all running machines at once.
        let stats = iced::futures::future::join_all(machines.iter().map(|m| {
            let a = args(&["-V", &v.name, "stats", "--name", &m.name, "--json"]);
            let running = m.running();
            async move {
                if !running {
                    return None;
                }
                let s = smolws(a, None).await.ok()?;
                serde_json::from_str::<Stats>(&s).ok()
            }
        }))
        .await;
        for (m, s) in machines.iter_mut().zip(stats) {
            m.stats = s;
        }
        v.machines = machines;
    }
    Ok(vaults)
}

// ---------- relays: port forwards and Markdown previews ----------

/// A long-running `smolws forward` or `smolws md`: both publish a guest port on the host's
/// loopback through the namespace relay, and run until stopped.
struct Forward {
    id: u64,
    vault: String,
    name: String,
    host: u16,
    vm: u16,
    /// Path rendered by `smolws md`; None for a plain forward.
    md: Option<String>,
    child: Child,
    log: Arc<Mutex<String>>,
}

impl Forward {
    fn key(&self) -> String {
        format!("{}-{}-{}", self.vault, self.name, self.host)
    }

    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// `md` prints the page it opened ("smolws: opened http://127.0.0.1:PORT/PAGE"); forwards
    /// and not-yet-ready previews use the root.
    fn url(&self) -> String {
        let log = self.log();
        log.lines()
            .filter(|l| l.starts_with("smolws: open"))
            .find_map(|l| l.split_whitespace().find(|w| w.starts_with("http://127.0.0.1:")))
            .map(str::to_string)
            .unwrap_or_else(|| format!("http://127.0.0.1:{}/", self.host))
    }

    fn describe(&self) -> String {
        match &self.md {
            Some(path) => format!("Markdown {path} in {} on 127.0.0.1:{}", self.name, self.host),
            None => format!("forward 127.0.0.1:{} to {} port {}", self.host, self.name, self.vm),
        }
    }

    /// SIGTERM to the whole process group, like Ctrl+C in a terminal: bash's EXIT trap then
    /// removes the socket and the namespace relay. SIGKILL if it is still there after 3 s; a
    /// Markdown preview gets 20 s, since its trap also stops go-grip inside the guest.
    fn stop(mut self) -> JoinHandle<()> {
        let pgid = self.child.id() as i32;
        let grace = if self.md.is_some() { 200 } else { 30 };
        unsafe { libc::kill(-pgid, libc::SIGTERM) };
        thread::spawn(move || {
            for _ in 0..grace {
                if let Ok(Some(_)) = self.child.try_wait() {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            let _ = self.child.wait();
        })
    }
}

fn spawn_relay(id: u64, vault: &str, name: &str, host: u16, vm: u16, md: Option<String>) -> Result<Forward, String> {
    let ports = format!("{host}:{vm}");
    let port = host.to_string();
    let a: Vec<&str> = match &md {
        Some(path) => vec!["-V", vault, "md", name, "-p", &port, path],
        None => vec!["-V", vault, "forward", name, &ports],
    };
    let mut child = Command::new(bin())
        .args(a)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let log = Arc::new(Mutex::new(String::new()));
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as _),
        child.stderr.take().map(|p| Box::new(p) as _),
    ];
    for mut pipe in pipes.into_iter().flatten() {
        let log = log.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = pipe.read(&mut buf) {
                log.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
    }
    Ok(Forward {
        id,
        vault: vault.into(),
        name: name.into(),
        host,
        vm,
        md,
        child,
        log,
    })
}

/// Waits until smolws reports the relay is up ("Ctrl+C to stop") or an error, at most 15 s
/// (Markdown previews wait for go-grip to start).
async fn forward_settled(log: Arc<Mutex<String>>) {
    for _ in 0..150 {
        let l = log.lock().unwrap().clone();
        if l.contains("Ctrl+C") || l.contains("smolws:") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Relay sockets of forwards started elsewhere (a terminal's `smolws forward` or `md`).
fn external_forwards(own: &[Forward]) -> Vec<String> {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let Ok(entries) = std::fs::read_dir(format!("{dir}/smolws")) else {
        return Vec::new();
    };
    let mut l: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let k = n.strip_prefix("fwd-")?.strip_suffix(".sock")?.to_string();
            (!own.iter().any(|f| f.key() == k)).then_some(k)
        })
        .collect();
    l.sort();
    l
}

fn spawn_detached(program: &str, a: &[&str]) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(a)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    thread::spawn(move || child.wait());
    Ok(())
}

// ---------- app ----------

#[derive(Debug, Clone)]
enum Action {
    Start(String, String),
    Stop(String, String),
    Delete(String, String),
    Logs(String, String),
    Terminal(String, String),
    Lock(String),
    Unlock(String),
    Create,
    CreateVault,
    Forward {
        vault: String,
        name: String,
        host: u16,
        vm: u16,
    },
    /// Forward with ports typed in the workspace panel.
    ForwardCustom(String, String),
    Markdown(String, String),
    Grow(String),
    Passwd(String),
    Resize(String, String),
    Pause(String, String),
    Resume(String, String),
    Egress(String, String),
    Images(String, String),
    Prune(String, String),
    PruneAll(String, String),
}

impl Action {
    /// Actions that lose work ask first.
    fn confirm(&self) -> Option<String> {
        match self {
            Action::Stop(_, n) => Some(format!("Stop workspace '{n}'?")),
            Action::Delete(_, n) => Some(format!("Delete workspace '{n}' and its disk? This cannot be undone.")),
            Action::Lock(v) => Some(format!("Lock vault '{v}'? This stops all its workspaces.")),
            Action::PruneAll(_, n) => Some(format!(
                "Remove every cached image of '{n}'? They are downloaded again when next needed."
            )),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Refreshed(Result<Vec<Vault>, String>),
    Request(Action),
    Confirm,
    Cancel,
    Done(String, Result<String, String>),
    ForwardSettled(u64),
    StopForward(u64),
    OpenUrl(String),
    Pass(String, String),
    NewName(String),
    NewImage(String),
    NewCpus(String),
    NewMem(String),
    NewNet(bool),
    Select(String),
    OpenPanel(Panel),
    ClosePanel,
    ToggleActivity,
    VaultName(String),
    VaultSize(String),
    VaultPass(String),
    VaultPass2(String),
    Input(Field, String),
    ToggleMore(String),
    CloseOutput,
    CloseRequested,
    TrayReady(bool),
    ShowWindow,
    ToggleWindow,
    Quit,
    Noop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Panel {
    None,
    NewWorkspace,
    NewVault,
    VaultSettings,
}

/// Text fields of the vault settings and workspace panels.
#[derive(Debug, Clone, Copy)]
enum Field {
    GrowSize,
    GrowPass,
    PwOld,
    PwNew,
    PwNew2,
    Cpus,
    Mem,
    FwHost,
    FwGuest,
    MdPath,
    MdPort,
}

#[derive(Default)]
struct Inputs {
    grow_size: String,
    grow_pass: String,
    pw_old: String,
    pw_new: String,
    pw_new2: String,
    cpus: String,
    mem: String,
    fw_host: String,
    fw_guest: String,
    md_path: String,
    md_port: String,
}

impl Inputs {
    fn get_mut(&mut self, f: Field) -> &mut String {
        match f {
            Field::GrowSize => &mut self.grow_size,
            Field::GrowPass => &mut self.grow_pass,
            Field::PwOld => &mut self.pw_old,
            Field::PwNew => &mut self.pw_new,
            Field::PwNew2 => &mut self.pw_new2,
            Field::Cpus => &mut self.cpus,
            Field::Mem => &mut self.mem,
            Field::FwHost => &mut self.fw_host,
            Field::FwGuest => &mut self.fw_guest,
            Field::MdPath => &mut self.md_path,
            Field::MdPort => &mut self.md_port,
        }
    }
}

/// Recent usage samples of one workspace, for the traces.
#[derive(Default)]
struct History {
    cpu: VecDeque<f32>,
    mem: VecDeque<f32>,
}

struct Output {
    title: String,
    text: String,
    failed: bool,
}

struct App {
    vaults: Vec<Vault>,
    error: Option<String>,
    refreshing: bool,
    busy: Option<String>,
    confirm: Option<Action>,
    output: Option<Output>,
    pass: HashMap<String, String>,
    forwards: Vec<Forward>,
    external: Vec<String>,
    next_id: u64,
    selected: Option<String>,
    panel: Panel,
    /// Close the open form once its create command succeeds.
    close_panel_on_success: bool,
    history: HashMap<String, History>,
    activity_open: bool,
    new_name: String,
    new_image: String,
    new_cpus: String,
    new_mem: String,
    new_net: bool,
    nv_name: String,
    nv_size: String,
    nv_pass: String,
    nv_pass2: String,
    inputs: Inputs,
    /// "vault/name" of the workspace whose panel is open.
    expanded: Option<String>,
    window: Option<window::Id>,
    tray: bool,
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let mut app = App {
            vaults: Vec::new(),
            error: None,
            refreshing: false,
            busy: None,
            confirm: None,
            output: None,
            pass: HashMap::new(),
            forwards: Vec::new(),
            external: Vec::new(),
            next_id: 0,
            selected: None,
            panel: Panel::None,
            close_panel_on_success: false,
            history: HashMap::new(),
            activity_open: false,
            new_name: String::new(),
            new_image: String::new(),
            new_cpus: String::new(),
            new_mem: String::new(),
            new_net: true,
            nv_name: String::new(),
            nv_size: "40G".into(),
            nv_pass: String::new(),
            nv_pass2: String::new(),
            inputs: Inputs::default(),
            expanded: None,
            window: None,
            tray: false,
        };
        if std::env::args().any(|a| a == "--hidden") {
            (app, Task::none())
        } else {
            let open = app.open_window();
            (app, open)
        }
    }

    fn open_window(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            return window::gain_focus(id);
        }
        let (id, open) = window::open(window::Settings {
            size: Size::new(1320.0, 680.0),
            exit_on_close_request: false,
            ..Default::default()
        });
        self.window = Some(id);
        Task::batch([open.map(|_| Message::Noop), self.refresh()])
    }

    fn hide_window(&mut self) -> Task<Message> {
        match self.window.take() {
            Some(id) => window::close(id),
            None => Task::none(),
        }
    }

    /// Forwards are our children; never leave relays behind.
    fn quit(&mut self) -> Task<Message> {
        let handles: Vec<_> = self.forwards.drain(..).map(Forward::stop).collect();
        for h in handles {
            let _ = h.join();
        }
        iced::exit()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            window::close_requests().map(|_| Message::CloseRequested),
            Subscription::run(tray_events),
        ])
    }

    fn refresh(&mut self) -> Task<Message> {
        if self.refreshing {
            return Task::none();
        }
        self.refreshing = true;
        Task::perform(snapshot(), Message::Refreshed)
    }

    fn run(&mut self, a: Vec<String>, stdin: Option<String>) -> Task<Message> {
        let title = format!("$ smolws {}", a.join(" "));
        self.busy = Some(title.clone());
        self.output = Some(Output {
            title: title.clone(),
            text: "running…".into(),
            failed: false,
        });
        Task::perform(smolws(a, stdin), move |r| Message::Done(title, r))
    }

    /// Shows a result in the activity bar; failures open it so the reason is visible.
    fn show(&mut self, title: impl Into<String>, text: impl Into<String>, failed: bool) {
        self.output = Some(Output {
            title: title.into(),
            text: text.into(),
            failed,
        });
        if failed {
            self.activity_open = true;
        }
    }

    /// Appends the latest stats to each running workspace's history; drops stopped ones.
    fn record_history(&mut self) {
        let mut seen = std::collections::HashSet::new();
        for v in &self.vaults {
            for m in &v.machines {
                let Some(s) = &m.stats else { continue };
                let key = format!("{}/{}", v.name, m.name);
                let h = self.history.entry(key.clone()).or_default();
                let mem = 100.0 * s.memory.used_bytes as f32 / s.memory.total_bytes.max(1) as f32;
                h.cpu.push_back(s.cpu_percent / m.cpus.max(1) as f32);
                h.mem.push_back(mem);
                for q in [&mut h.cpu, &mut h.mem] {
                    while q.len() > ui::TRACE_LEN {
                        q.pop_front();
                    }
                }
                seen.insert(key);
            }
        }
        self.history.retain(|k, _| seen.contains(k));
    }

    /// Drops forwards whose process has exited (e.g. the VM stopped) and reports why.
    fn reap_forwards(&mut self) {
        let mut i = 0;
        while i < self.forwards.len() {
            if let Ok(Some(status)) = self.forwards[i].child.try_wait() {
                let f = self.forwards.remove(i);
                self.show(
                    format!("forward 127.0.0.1:{} ended ({status})", f.host),
                    f.log(),
                    !status.success(),
                );
            } else {
                i += 1;
            }
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.reap_forwards();
                // Hidden in the tray: keep reaping forwards, skip the stats polling.
                if self.window.is_some() {
                    return self.refresh();
                }
            }
            Message::Refreshed(r) => {
                self.refreshing = false;
                match r {
                    Ok(v) => {
                        self.vaults = v;
                        self.error = None;
                        self.record_history();
                        // Keep the selection; otherwise prefer an unlocked vault.
                        if !self.vaults.iter().any(|v| Some(&v.name) == self.selected.as_ref()) {
                            self.selected = self
                                .vaults
                                .iter()
                                .find(|v| v.unlocked)
                                .or(self.vaults.first())
                                .map(|v| v.name.clone());
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
                self.external = external_forwards(&self.forwards);
            }
            Message::Request(action) => {
                if action.confirm().is_some() {
                    self.confirm = Some(action);
                } else {
                    return self.execute(action);
                }
            }
            Message::Confirm => {
                if let Some(action) = self.confirm.take() {
                    return self.execute(action);
                }
            }
            Message::Cancel => self.confirm = None,
            Message::Done(title, r) => {
                self.busy = None;
                let ok = r.is_ok();
                match r {
                    Ok(out) => self.show(title, out, false),
                    Err(out) => self.show(title, out, true),
                }
                if std::mem::take(&mut self.close_panel_on_success) && ok {
                    self.panel = Panel::None;
                }
                return self.refresh();
            }
            Message::ForwardSettled(id) => {
                self.busy = None;
                self.reap_forwards();
                if let Some(f) = self.forwards.iter().find(|f| f.id == id) {
                    let (title, log) = (f.describe(), f.log());
                    self.show(title, log, false);
                }
                self.external = external_forwards(&self.forwards);
            }
            Message::StopForward(id) => {
                if let Some(i) = self.forwards.iter().position(|f| f.id == id) {
                    let f = self.forwards.remove(i);
                    self.show(format!("stopped {}", f.describe()), f.log(), false);
                    f.stop();
                }
            }
            Message::OpenUrl(url) => {
                if let Err(e) = spawn_detached("xdg-open", &[&url]) {
                    self.show("open", e, true);
                }
            }
            Message::Pass(v, p) => {
                self.pass.insert(v, p);
            }
            Message::Select(v) => {
                self.selected = Some(v);
                self.confirm = None;
                if self.panel == Panel::NewWorkspace {
                    self.panel = Panel::None;
                }
            }
            Message::OpenPanel(p) => self.panel = p,
            Message::ClosePanel => self.panel = Panel::None,
            Message::ToggleActivity => self.activity_open = !self.activity_open,
            Message::NewName(s) => self.new_name = s,
            Message::NewImage(s) => self.new_image = s,
            Message::NewCpus(s) => self.new_cpus = s,
            Message::NewMem(s) => self.new_mem = s,
            Message::NewNet(b) => self.new_net = b,
            Message::CloseOutput => {
                self.output = None;
                self.activity_open = false;
            }
            Message::VaultName(s) => self.nv_name = s,
            Message::VaultSize(s) => self.nv_size = s,
            Message::VaultPass(s) => self.nv_pass = s,
            Message::VaultPass2(s) => self.nv_pass2 = s,
            Message::Input(f, s) => *self.inputs.get_mut(f) = s,
            Message::ToggleMore(key) => {
                // One panel at a time; its fields start empty for each workspace.
                let open = self.expanded.as_ref() != Some(&key);
                let keep = std::mem::take(&mut self.inputs);
                self.inputs = Inputs {
                    grow_size: keep.grow_size,
                    grow_pass: keep.grow_pass,
                    ..Inputs::default()
                };
                self.expanded = open.then_some(key);
            }
            Message::CloseRequested if self.tray => return self.hide_window(),
            Message::CloseRequested | Message::Quit => return self.quit(),
            Message::TrayReady(ok) => self.tray = ok,
            Message::ShowWindow => return self.open_window(),
            Message::ToggleWindow => {
                return if self.window.is_some() {
                    self.hide_window()
                } else {
                    self.open_window()
                };
            }
            Message::Noop => {}
        }
        Task::none()
    }

    fn execute(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Start(v, n) => self.run(args(&["-V", &v, "start", "--name", &n]), None),
            Action::Stop(v, n) => self.run(args(&["-V", &v, "stop", "--name", &n]), None),
            Action::Delete(v, n) => self.run(args(&["-V", &v, "delete", "--force", "--name", &n]), None),
            Action::Logs(v, n) => {
                self.activity_open = true;
                self.run(args(&["-V", &v, "logs", "--name", &n, "--tail", "300"]), None)
            }
            Action::Lock(v) => {
                let (gone, keep): (Vec<_>, Vec<_>) = self.forwards.drain(..).partition(|f| f.vault == v);
                self.forwards = keep;
                for h in gone.into_iter().map(Forward::stop).collect::<Vec<_>>() {
                    let _ = h.join();
                }
                self.run(args(&["-V", &v, "lock"]), None)
            }
            Action::Unlock(v) => {
                let pass = self.pass.remove(&v).unwrap_or_default();
                if pass.is_empty() {
                    self.show(format!("unlock {v}"), "Enter the passphrase first.", true);
                    return Task::none();
                }
                // cryptsetup reads a non-tty stdin up to the newline.
                self.run(args(&["-V", &v, "unlock"]), Some(pass + "\n"))
            }
            Action::CreateVault => {
                let (v, size) = (self.nv_name.trim().to_string(), self.nv_size.trim().to_string());
                let problem = if v.is_empty() || size.is_empty() {
                    Some("Vault name and size are required.")
                } else if self.vaults.iter().any(|x| x.name == v) {
                    Some("A vault with that name already exists.")
                } else if self.nv_pass.is_empty() {
                    Some("Enter a passphrase.")
                } else if self.nv_pass != self.nv_pass2 {
                    Some("Passphrases differ.")
                } else {
                    None
                };
                if let Some(p) = problem {
                    self.show("new vault", p, true);
                    return Task::none();
                }
                let pass = std::mem::take(&mut self.nv_pass) + "\n";
                self.nv_pass2.clear();
                // Select the new vault so the next workspace lands in it.
                self.selected = Some(v.clone());
                self.close_panel_on_success = true;
                // Non-tty `init` reads the new passphrase as one line from stdin.
                self.run(args(&["-V", &v, "init", &size]), Some(pass))
            }
            Action::Create => {
                let v = self.selected.clone().unwrap_or_default();
                let n = self.new_name.trim().to_string();
                if v.is_empty() || n.is_empty() {
                    self.show("new workspace", "Select a vault and enter a name.", true);
                    return Task::none();
                }
                let mut a = args(&["-V", &v, "new", &n]);
                if !self.new_image.trim().is_empty() {
                    a.extend(args(&["--image", self.new_image.trim()]));
                }
                let sizes = [("--cpus", self.new_cpus.clone()), ("--mem", self.new_mem.clone())];
                for (flag, val) in sizes {
                    let val = val.trim();
                    if val.is_empty() {
                        continue;
                    }
                    if val.parse::<u32>().is_err() {
                        self.show("new workspace", format!("{flag} must be a number"), true);
                        return Task::none();
                    }
                    a.extend(args(&[flag, val]));
                }
                if self.new_net {
                    a.push("--net".into());
                }
                self.close_panel_on_success = true;
                self.run(a, None)
            }
            Action::Terminal(v, n) => {
                let mut cmd = terminal();
                let prog = cmd.remove(0);
                cmd.extend([bin(), "-V".into(), v, "shell".into(), n.clone()]);
                let a: Vec<&str> = cmd.iter().map(String::as_str).collect();
                match spawn_detached(&prog, &a) {
                    Ok(()) => self.show("terminal", format!("Opened a shell in '{n}'."), false),
                    Err(e) => self.show("terminal", e, true),
                }
                Task::none()
            }
            Action::Forward { vault, name, host, vm } => self.start_relay(vault, name, host, vm, None),
            Action::ForwardCustom(v, n) => {
                let host = self.inputs.fw_host.trim().parse::<u16>();
                let guest = match self.inputs.fw_guest.trim() {
                    "" => host.clone(),
                    g => g.parse::<u16>(),
                };
                match (host, guest) {
                    (Ok(h), Ok(g)) if h > 0 && g > 0 => self.start_relay(v, n, h, g, None),
                    _ => {
                        self.show(
                            "forward",
                            "Enter a host port (1-65535); the guest port defaults to the same number.",
                            true,
                        );
                        Task::none()
                    }
                }
            }
            Action::Markdown(v, n) => {
                let port = match self.inputs.md_port.trim() {
                    "" => Ok(6419),
                    p => p.parse::<u16>(),
                };
                let path = match self.inputs.md_path.trim() {
                    "" => ".".to_string(),
                    p => p.to_string(),
                };
                match port {
                    Ok(p) if p >= 1024 => self.start_relay(v, n, p, p, Some(path)),
                    _ => {
                        self.show("markdown", "The port must be a number from 1024 to 65535.", true);
                        Task::none()
                    }
                }
            }
            Action::Grow(v) => {
                let size = self.inputs.grow_size.trim().to_string();
                if size.is_empty() {
                    self.show(
                        "grow vault",
                        "Enter how much to add (e.g. +10G) or a new total size (e.g. 60G).",
                        true,
                    );
                    return Task::none();
                }
                let pass = std::mem::take(&mut self.inputs.grow_pass);
                if pass.is_empty() {
                    self.show(
                        "grow vault",
                        "Enter the vault passphrase; resizing the encryption needs it.",
                        true,
                    );
                    return Task::none();
                }
                self.close_panel_on_success = true;
                // cryptsetup resize reads the passphrase from a non-tty stdin.
                self.run(args(&["-V", &v, "grow", &size]), Some(pass + "\n"))
            }
            Action::Passwd(v) => {
                let i = &mut self.inputs;
                let problem = if i.pw_old.is_empty() || i.pw_new.is_empty() {
                    Some("Enter the current and the new passphrase.")
                } else if i.pw_new != i.pw_new2 {
                    Some("The new passphrases differ.")
                } else {
                    None
                };
                if let Some(p) = problem {
                    self.show("change passphrase", p, true);
                    return Task::none();
                }
                let (old, new) = (std::mem::take(&mut i.pw_old), std::mem::take(&mut i.pw_new));
                i.pw_new2.clear();
                self.close_panel_on_success = true;
                // luksChangeKey on a non-tty stdin: current passphrase, then the new one.
                self.run(args(&["-V", &v, "passwd"]), Some(format!("{old}\n{new}\n{new}\n")))
            }
            Action::Resize(v, n) => {
                let mut a = args(&["-V", &v, "resize", "--name", &n]);
                let sizes = [
                    ("--cpus", self.inputs.cpus.trim().to_string()),
                    ("--mem", self.inputs.mem.trim().to_string()),
                ];
                for (flag, val) in sizes {
                    let val = val.as_str();
                    if val.is_empty() {
                        continue;
                    }
                    if val.parse::<u32>().is_err() {
                        self.show("resize", format!("{flag} must be a whole number"), true);
                        return Task::none();
                    }
                    a.extend(args(&[flag, val]));
                }
                if a.len() == 5 {
                    self.show("resize", "Enter a CPU count, a memory size in MiB, or both.", true);
                    return Task::none();
                }
                self.run(a, None)
            }
            Action::Pause(v, n) => self.run(args(&["-V", &v, "pause", "--name", &n]), None),
            Action::Resume(v, n) => self.run(args(&["-V", &v, "resume", "--name", &n]), None),
            Action::Egress(v, n) => {
                self.activity_open = true;
                self.run(args(&["-V", &v, "egress-events", "--name", &n, "--limit", "200"]), None)
            }
            Action::Images(v, n) => {
                self.activity_open = true;
                self.run(args(&["-V", &v, "images", "--name", &n]), None)
            }
            Action::Prune(v, n) => self.run(args(&["-V", &v, "prune", "--name", &n]), None),
            Action::PruneAll(v, n) => self.run(args(&["-V", &v, "prune", "--all", "--name", &n]), None),
        }
    }

    /// Starts a forward (md None) or a Markdown preview; both own a host port until stopped.
    fn start_relay(&mut self, vault: String, name: String, host: u16, vm: u16, md: Option<String>) -> Task<Message> {
        if let Some(f) = self.forwards.iter().find(|f| f.host == host) {
            self.show(
                "forward",
                format!("127.0.0.1:{host} is already used by {}", f.describe()),
                true,
            );
            return Task::none();
        }
        self.next_id += 1;
        let id = self.next_id;
        match spawn_relay(id, &vault, &name, host, vm, md) {
            Ok(f) => {
                let log = f.log.clone();
                self.busy = Some(f.describe());
                self.forwards.push(f);
                Task::perform(forward_settled(log), move |_| Message::ForwardSettled(id))
            }
            Err(e) => {
                self.show("forward", e, true);
                Task::none()
            }
        }
    }
}

fn human(b: u64) -> String {
    const G: f64 = (1u64 << 30) as f64;
    if b as f64 >= G {
        format!("{:.1}G", b as f64 / G)
    } else {
        format!("{}M", b >> 20)
    }
}
