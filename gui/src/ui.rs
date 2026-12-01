// SPDX-License-Identifier: GPL-3.0-or-later
//! Look and layout. Direction: an Operate surface. A petrol rail holds the vaults (the
//! encrypted compartments everything lives in); the dark ground holds the selected vault's
//! workspaces as plain rows. The one signature element is each running workspace's live CPU
//! and memory history, drawn from real samples. Everything else stays quiet and standard.

use std::collections::VecDeque;
use std::sync::LazyLock;

use iced::font::Weight;
use iced::widget::{
    button, canvas, column, container, progress_bar, row, rule, scrollable, space, svg, text, text_input, tooltip,
};
use iced::{
    Background, Border, Center, Color, Element, Fill, Font, Length, Point, Rectangle, Renderer, Shadow, Theme, Vector,
    mouse, theme,
};

use crate::{Action, App, Field, Machine, Message, Panel, Vault, human};

type El<'a> = Element<'a, Message>;

// ---------- palette ----------

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// Dark by default: a graphite ground with a cool cast, a deeper petrol rail, light ink.
// Primary buttons are light brass with dark text, which keeps them above 4.5:1.
const PETROL: Color = rgb(0x0E2A30); // rail
const PETROL_HI: Color = rgb(0x1C4750); // selected rail item
const PETROL_HOVER: Color = rgb(0x163840);
const RAIL_TEXT: Color = rgb(0xDCE8E6);
const RAIL_MUTED: Color = rgb(0x8FAAA7);
const GROUND: Color = rgb(0x172024);
const SURFACE: Color = rgb(0x1F292E); // forms, activity bar, chips; also text on filled buttons
const HOVER: Color = rgb(0x2A363C);
const LINE: Color = rgb(0x2E3A40);
const INK: Color = rgb(0xE3EBEA);
const MUTED: Color = rgb(0x93A4A7);
const BRASS: Color = rgb(0xC9933A); // primary actions, memory trace
const BRASS_DARK: Color = rgb(0xD9A54E); // hover: lighter on dark
const BRASS_TINT: Color = rgb(0x3A2F1D);
const TRACE: Color = rgb(0x52A7B4); // CPU trace
const TRACE_HOVER: Color = rgb(0x66B8C4);
const RUN: Color = rgb(0x5DBE8B);
const DANGER: Color = rgb(0xE26B5D);
const DANGER_HOVER: Color = rgb(0xEC8073);
const DANGER_TINT: Color = rgb(0x3B2522);

pub fn theme() -> Theme {
    Theme::custom(
        "smolws",
        theme::Palette {
            background: GROUND,
            text: INK,
            primary: BRASS,
            success: RUN,
            warning: BRASS,
            danger: DANGER,
        },
    )
}

// ---------- type ----------

pub const SANS: Font = Font::with_name("Instrument Sans");
const MONO: Font = Font::with_name("JetBrains Mono");

fn sans(weight: Weight) -> Font {
    Font { weight, ..SANS }
}

pub const FONTS: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/InstrumentSans-400.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-500.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-600.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-700.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-400.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-500.ttf"),
];

// ---------- icons (Lucide, ISC) ----------

#[derive(Clone, Copy)]
enum Icon {
    Lock,
    LockOpen,
    Play,
    Stop,
    Terminal,
    Logs,
    Trash,
    Plus,
    Close,
    Vault,
    Forward,
    Alert,
    Settings,
    More,
    Pause,
    Document,
    Shield,
    Package,
}

static ICONS: LazyLock<[svg::Handle; 18]> = LazyLock::new(|| {
    [
        include_bytes!("../assets/icons/lock.svg").as_slice(),
        include_bytes!("../assets/icons/lock-open.svg"),
        include_bytes!("../assets/icons/play.svg"),
        include_bytes!("../assets/icons/square.svg"),
        include_bytes!("../assets/icons/terminal.svg"),
        include_bytes!("../assets/icons/scroll-text.svg"),
        include_bytes!("../assets/icons/trash-2.svg"),
        include_bytes!("../assets/icons/plus.svg"),
        include_bytes!("../assets/icons/x.svg"),
        include_bytes!("../assets/icons/vault.svg"),
        include_bytes!("../assets/icons/arrow-right-left.svg"),
        include_bytes!("../assets/icons/circle-alert.svg"),
        include_bytes!("../assets/icons/sliders-horizontal.svg"),
        include_bytes!("../assets/icons/ellipsis.svg"),
        include_bytes!("../assets/icons/pause.svg"),
        include_bytes!("../assets/icons/file-text.svg"),
        include_bytes!("../assets/icons/shield-alert.svg"),
        include_bytes!("../assets/icons/package.svg"),
    ]
    .map(svg::Handle::from_memory)
});

fn icon<'a>(i: Icon, size: f32, color: Color) -> svg::Svg<'a> {
    svg(ICONS[i as usize].clone())
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
}

// ---------- widget styles ----------

fn radius(r: f32) -> Border {
    Border {
        radius: r.into(),
        ..Border::default()
    }
}

fn outline(color: Color, r: f32) -> Border {
    Border {
        color,
        width: 1.0,
        radius: r.into(),
    }
}

fn btn(bg: Option<Color>, fg: Color, border: Border, status: button::Status, hover: Color) -> button::Style {
    let bg = match status {
        button::Status::Hovered | button::Status::Pressed => Some(hover),
        _ => bg,
    };
    let disabled = matches!(status, button::Status::Disabled);
    let fade = |c: Color| if disabled { c.scale_alpha(0.45) } else { c };
    button::Style {
        background: bg.map(|c| Background::Color(fade(c))),
        text_color: fade(fg),
        border,
        shadow: Shadow::default(),
        snap: true,
    }
}

fn primary(_: &Theme, s: button::Status) -> button::Style {
    btn(Some(BRASS), SURFACE, radius(6.0), s, BRASS_DARK)
}

fn quiet(_: &Theme, s: button::Status) -> button::Style {
    btn(Some(SURFACE), INK, outline(LINE, 6.0), s, HOVER)
}

fn quiet_danger(_: &Theme, s: button::Status) -> button::Style {
    btn(Some(SURFACE), DANGER, outline(LINE, 6.0), s, DANGER_TINT)
}

fn danger(_: &Theme, s: button::Status) -> button::Style {
    btn(Some(DANGER), SURFACE, radius(6.0), s, DANGER_HOVER)
}

fn bare(_: &Theme, s: button::Status) -> button::Style {
    btn(None, MUTED, radius(6.0), s, HOVER)
}

fn rail_item(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        btn(
            selected.then_some(PETROL_HI),
            RAIL_TEXT,
            radius(8.0),
            s,
            if selected { PETROL_HI } else { PETROL_HOVER },
        )
    }
}

fn rail_bare(_: &Theme, s: button::Status) -> button::Style {
    btn(None, RAIL_MUTED, radius(6.0), s, PETROL_HOVER)
}

fn port_chip(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, s| {
        if active {
            btn(Some(TRACE), SURFACE, radius(5.0), s, TRACE_HOVER)
        } else {
            btn(Some(GROUND), INK, outline(LINE, 5.0), s, HOVER)
        }
    }
}

fn field(_: &Theme, s: text_input::Status) -> text_input::Style {
    let focused = matches!(s, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(SURFACE),
        border: outline(if focused { TRACE } else { LINE }, 6.0),
        icon: MUTED,
        placeholder: rgb(0x7F9093),
        value: INK,
        selection: rgb(0x2D5A64),
    }
}

fn fill(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(color.into()),
        ..container::Style::default()
    }
}

fn tip<'a>(label: String) -> El<'a> {
    container(text(label).size(12).color(SURFACE))
        .padding([4, 8])
        .style(|_| container::Style {
            background: Some(INK.into()),
            border: radius(5.0),
            ..container::Style::default()
        })
        .into()
}

/// An icon + label button.
fn labeled<'a>(i: Icon, label: &'a str, fg: Color) -> button::Button<'a, Message> {
    button(
        row![icon(i, 15.0, fg), text(label).size(13).font(sans(Weight::Medium))]
            .spacing(6)
            .align_y(Center),
    )
    .padding([6, 12])
}

// ---------- live traces (the signature element) ----------

/// A workspace's recent usage, oldest first, as percentages.
pub struct Trace<'a> {
    samples: &'a VecDeque<f32>,
    color: Color,
}

pub const TRACE_LEN: usize = 90; // 3 minutes at the 2 s refresh

impl canvas::Program<Message> for Trace<'_> {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let base = canvas::Path::line(Point::new(0.0, h - 0.5), Point::new(w, h - 0.5));
        frame.stroke(&base, canvas::Stroke::default().with_color(LINE).with_width(1.0));
        let n = self.samples.len();
        if n >= 2 {
            let step = w / (TRACE_LEN - 1) as f32;
            let x0 = w - step * (n - 1) as f32; // newest sample sits on the right edge
            let pt = |i: usize, v: f32| {
                Point::new(
                    x0 + step * i as f32,
                    h - 1.0 - (v.clamp(0.0, 100.0) / 100.0) * (h - 3.0),
                )
            };
            let line = canvas::Path::new(|b| {
                for (i, v) in self.samples.iter().enumerate() {
                    if i == 0 {
                        b.move_to(pt(i, *v))
                    } else {
                        b.line_to(pt(i, *v))
                    }
                }
            });
            let area = canvas::Path::new(|b| {
                b.move_to(Point::new(x0, h));
                for (i, v) in self.samples.iter().enumerate() {
                    b.line_to(pt(i, *v));
                }
                b.line_to(Point::new(w, h));
                b.close();
            });
            frame.fill(&area, self.color.scale_alpha(0.12));
            frame.stroke(&line, canvas::Stroke::default().with_color(self.color).with_width(1.5));
        }
        vec![frame.into_geometry()]
    }
}

fn trace<'a>(label: &'a str, value: String, samples: Option<&'a VecDeque<f32>>, color: Color) -> El<'a> {
    static EMPTY: VecDeque<f32> = VecDeque::new();
    column![
        row![
            text(label).size(12).color(MUTED),
            space::horizontal(),
            text(value).size(12).font(MONO).color(INK),
        ],
        canvas(Trace {
            samples: samples.unwrap_or(&EMPTY),
            color
        })
        .width(Fill)
        .height(44),
    ]
    .spacing(4)
    .width(Fill)
    .into()
}

// ---------- screens ----------

impl App {
    pub fn view(&self, _window: iced::window::Id) -> El<'_> {
        let main = column![self.view_header()]
            .push(self.confirm.as_ref().map(|a| self.view_confirm(a)))
            .push(self.error.as_ref().map(|e| notice(e.clone())))
            .push(match self.panel {
                Panel::NewWorkspace => Some(self.view_new_workspace()),
                Panel::NewVault => Some(self.view_new_vault()),
                Panel::VaultSettings => Some(self.view_vault_settings()),
                Panel::None => None,
            })
            .push(self.view_body())
            .push(self.output.as_ref().map(|_| self.view_activity()));
        row![
            self.view_rail(),
            container(main).width(Fill).height(Fill).style(fill(GROUND))
        ]
        .into()
    }

    fn selected_vault(&self) -> Option<&Vault> {
        self.selected
            .as_ref()
            .and_then(|s| self.vaults.iter().find(|v| &v.name == s))
    }

    fn idle(&self) -> bool {
        self.busy.is_none()
    }

    fn act(&self, action: Action) -> Option<Message> {
        self.idle().then_some(Message::Request(action))
    }

    // ----- rail -----

    fn view_rail(&self) -> El<'_> {
        let brand = row![
            icon(Icon::Vault, 20.0, RAIL_TEXT),
            text("smolws").size(18).font(sans(Weight::Semibold)).color(RAIL_TEXT),
        ]
        .spacing(10)
        .align_y(Center);

        let mut vaults = column![].spacing(4);
        for v in &self.vaults {
            vaults = vaults.push(self.view_rail_vault(v));
        }

        let new_vault = button(
            row![icon(Icon::Plus, 15.0, RAIL_MUTED), text("New vault").size(13)]
                .spacing(8)
                .align_y(Center),
        )
        .padding([6, 10])
        .width(Fill)
        .style(rail_bare)
        .on_press(Message::OpenPanel(Panel::NewVault));

        let mut forwards = column![text("Forwards").size(13).font(sans(Weight::Medium)).color(RAIL_MUTED)].spacing(6);
        if self.forwards.is_empty() && self.external.is_empty() {
            forwards = forwards.push(
                text("Click a port on a running workspace to reach it from this machine.")
                    .size(12)
                    .color(RAIL_MUTED),
            );
        }
        for f in &self.forwards {
            let url = f.url();
            let (glyph, first, second) = match &f.md {
                Some(path) => (
                    Icon::Document,
                    path.clone(),
                    format!("{} on 127.0.0.1:{}", f.name, f.host),
                ),
                None => (
                    Icon::Forward,
                    format!("127.0.0.1:{}", f.host),
                    format!("to {} port {}", f.name, f.vm),
                ),
            };
            forwards = forwards.push(
                row![
                    button(
                        row![
                            icon(glyph, 14.0, RAIL_MUTED),
                            column![
                                text(first).size(12).font(MONO).color(RAIL_TEXT),
                                text(second).size(12).color(RAIL_MUTED),
                            ]
                            .spacing(1),
                        ]
                        .spacing(8)
                        .align_y(Center),
                    )
                    .padding([4, 6])
                    .width(Fill)
                    .style(rail_bare)
                    .on_press(Message::OpenUrl(url)),
                    tooltip(
                        button(icon(Icon::Close, 14.0, RAIL_MUTED))
                            .padding(5)
                            .style(rail_bare)
                            .on_press(Message::StopForward(f.id)),
                        tip(if f.md.is_some() {
                            "Stop preview"
                        } else {
                            "Stop forwarding"
                        }
                        .into()),
                        tooltip::Position::Left,
                    ),
                ]
                .align_y(Center),
            );
        }
        for k in &self.external {
            forwards = forwards.push(
                column![
                    text(k).size(12).font(MONO).color(RAIL_MUTED),
                    text("started in a terminal").size(11).color(RAIL_MUTED),
                ]
                .padding([0, 6]),
            );
        }

        let content = column![
            brand,
            space::vertical().height(22),
            text("Vaults").size(13).font(sans(Weight::Medium)).color(RAIL_MUTED),
            space::vertical().height(6),
            vaults,
            new_vault,
            space::vertical().height(Fill),
            forwards,
        ]
        .padding([20, 14])
        .width(Fill)
        .height(Fill);
        container(content).width(252).height(Fill).style(fill(PETROL)).into()
    }

    fn view_rail_vault<'a>(&'a self, v: &'a Vault) -> El<'a> {
        let selected = self.selected.as_deref() == Some(v.name.as_str());
        let running = v.machines.iter().filter(|m| m.running()).count();
        let head = row![
            icon(
                if v.unlocked { Icon::LockOpen } else { Icon::Lock },
                15.0,
                if v.unlocked { RAIL_TEXT } else { RAIL_MUTED }
            ),
            text(&v.name).size(15).font(sans(Weight::Medium)).color(RAIL_TEXT),
            space::horizontal(),
            text(if running > 0 {
                format!("{running} running")
            } else {
                String::new()
            })
            .size(12)
            .color(RAIL_MUTED),
        ]
        .spacing(8)
        .align_y(Center);
        let detail: El<'a> = if v.unlocked {
            let (used, size) = (parse_size(&v.used), parse_size(&v.size));
            let pct = if size > 0.0 { 100.0 * used / size } else { 0.0 };
            let bar_color = if pct > 85.0 { rgb(0xE2A84B) } else { RAIL_TEXT };
            column![
                progress_bar(0.0..=100.0, pct)
                    .girth(3)
                    .style(move |_| progress_bar::Style {
                        background: Background::Color(Color::WHITE.scale_alpha(0.14)),
                        bar: Background::Color(bar_color),
                        border: radius(2.0),
                    }),
                text(format!("{} of {} used", v.used, v.size))
                    .size(12)
                    .color(RAIL_MUTED),
            ]
            .spacing(5)
            .into()
        } else {
            text("Locked").size(12).color(RAIL_MUTED).into()
        };
        button(column![head, detail].spacing(7))
            .padding([9, 10])
            .width(Fill)
            .style(rail_item(selected))
            .on_press(Message::Select(v.name.clone()))
            .into()
    }

    // ----- header, notices -----

    fn view_header(&self) -> El<'_> {
        let Some(v) = self.selected_vault() else {
            let msg = if self.vaults.is_empty() {
                "Loading vaults…"
            } else {
                "Select a vault"
            };
            return container(text(msg).size(15).color(MUTED)).padding([26, 28]).into();
        };
        let running = v.machines.iter().filter(|m| m.running()).count();
        let summary = if !v.unlocked {
            format!("Locked. {} encrypted file.", v.size)
        } else {
            let n = v.machines.len();
            format!(
                "{} of {} used. {} workspace{}, {} running.",
                v.used,
                v.size,
                n,
                if n == 1 { "" } else { "s" },
                running
            )
        };
        let mut actions = row![].spacing(8);
        if v.unlocked {
            actions = actions
                .push(
                    labeled(Icon::Plus, "New workspace", SURFACE)
                        .style(primary)
                        .on_press(Message::OpenPanel(Panel::NewWorkspace)),
                )
                .push(
                    labeled(Icon::Settings, "Vault settings", INK)
                        .style(quiet)
                        .on_press(Message::OpenPanel(Panel::VaultSettings)),
                )
                .push(
                    labeled(Icon::Lock, "Lock vault", INK)
                        .style(quiet)
                        .on_press_maybe(self.act(Action::Lock(v.name.clone()))),
                );
        }
        container(
            row![
                column![
                    text(&v.name).size(26).font(sans(Weight::Semibold)).color(INK),
                    text(summary).size(13).color(MUTED),
                ]
                .spacing(2),
                space::horizontal(),
                actions,
            ]
            .align_y(Center),
        )
        .padding([22, 28])
        .into()
    }

    fn view_confirm<'a>(&'a self, action: &'a Action) -> El<'a> {
        let (verb, destructive) = match action {
            Action::Stop(..) => ("Stop", false),
            Action::Delete(..) => ("Delete", true),
            Action::Lock(_) => ("Lock", false),
            Action::PruneAll(..) => ("Remove", true),
            _ => ("Confirm", false),
        };
        let go = labeled(Icon::Alert, verb, SURFACE).style(if destructive { danger } else { primary });
        let bar = container(
            row![
                text(action.confirm().unwrap_or_default()).size(14).color(INK),
                space::horizontal(),
                button(text("Cancel").size(13))
                    .padding([6, 12])
                    .style(quiet)
                    .on_press(Message::Cancel),
                go.on_press(Message::Confirm),
            ]
            .spacing(8)
            .align_y(Center),
        )
        .padding([12, 16])
        .width(Fill)
        .style(move |_| container::Style {
            background: Some((if destructive { DANGER_TINT } else { BRASS_TINT }).into()),
            border: radius(8.0),
            ..container::Style::default()
        });
        // A second .padding() on the same container would replace the first; the inset needs its own.
        container(bar)
            .padding(iced::Padding {
                top: 0.0,
                right: 28.0,
                bottom: 14.0,
                left: 28.0,
            })
            .into()
    }

    // ----- body -----

    fn view_body(&self) -> El<'_> {
        let Some(v) = self.selected_vault() else {
            return space::vertical().height(Fill).into();
        };
        if !v.unlocked {
            return self.view_locked(v);
        }
        if v.machines.is_empty() {
            return container(
                column![
                    text(format!("{} has no workspaces yet.", v.name))
                        .size(16)
                        .font(sans(Weight::Medium))
                        .color(INK),
                    text("A workspace is a microVM whose disk lives inside this vault.")
                        .size(13)
                        .color(MUTED),
                    labeled(Icon::Plus, "New workspace", SURFACE)
                        .style(primary)
                        .on_press(Message::OpenPanel(Panel::NewWorkspace)),
                ]
                .spacing(10),
            )
            .padding([28, 28])
            .height(Fill)
            .into();
        }
        let mut list = column![rule::horizontal(1).style(|_| rule::Style {
            color: LINE,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true
        })];
        for m in &v.machines {
            let key = format!("{}/{}", v.name, m.name);
            list = list.push(self.view_machine(v, m));
            if self.expanded.as_ref() == Some(&key) {
                list = list.push(self.view_details(v, m));
            }
            list = list.push(rule::horizontal(1).style(|_| rule::Style {
                color: LINE,
                radius: 0.0.into(),
                fill_mode: rule::FillMode::Full,
                snap: true,
            }));
        }
        scrollable(container(list).padding([0, 28])).height(Fill).into()
    }

    fn view_locked<'a>(&'a self, v: &'a Vault) -> El<'a> {
        let pass = self.pass.get(&v.name).map(String::as_str).unwrap_or("");
        let name = v.name.clone();
        container(
            column![
                row![
                    icon(Icon::Lock, 22.0, BRASS),
                    text(format!("{} is locked", v.name))
                        .size(18)
                        .font(sans(Weight::Semibold))
                        .color(INK)
                ]
                .spacing(10)
                .align_y(Center),
                text("Enter its passphrase to see and start its workspaces.")
                    .size(14)
                    .color(MUTED),
                row![
                    text_input("Passphrase", pass)
                        .secure(true)
                        .size(14)
                        .padding([8, 10])
                        .width(280)
                        .style(field)
                        .on_input(move |p| Message::Pass(name.clone(), p))
                        .on_submit(Message::Request(Action::Unlock(v.name.clone()))),
                    labeled(Icon::LockOpen, "Unlock", SURFACE)
                        .style(primary)
                        .on_press_maybe(self.act(Action::Unlock(v.name.clone()))),
                ]
                .spacing(8)
                .align_y(Center),
            ]
            .spacing(12),
        )
        .padding([28, 28])
        .height(Fill)
        .into()
    }

    fn view_machine<'a>(&'a self, v: &'a Vault, m: &'a Machine) -> El<'a> {
        let running = m.running();
        let (vn, mn) = (v.name.clone(), m.name.clone());

        let state_color = if running { RUN } else { MUTED };
        let dot = container(space()).width(8).height(8).style(move |_| container::Style {
            background: Some(state_color.into()),
            border: radius(4.0),
            ..container::Style::default()
        });
        let mut state = row![dot, text(cap(&m.state)).size(13).color(state_color)]
            .spacing(6)
            .align_y(Center);
        if m.network {
            state = state.push(text("VPN network").size(12).color(MUTED));
        }
        let identity = column![
            text(&m.name).size(17).font(sans(Weight::Semibold)).color(INK),
            state,
            text(format!(
                "{} CPU  {} MiB  {}",
                m.cpus,
                m.memory_mib,
                m.image.as_deref().unwrap_or("custom image")
            ))
            .size(12)
            .color(MUTED),
        ]
        .spacing(4);

        let key = format!("{}/{}", v.name, m.name);
        let usage: El<'a> = match (&m.stats, self.history.get(&key)) {
            (Some(s), h) => row![
                trace(
                    "CPU",
                    format!("{:.0}% of {}", s.cpu_percent, m.cpus),
                    h.map(|h| &h.cpu),
                    TRACE
                ),
                trace(
                    "Memory",
                    format!("{} of {}", human(s.memory.used_bytes), human(s.memory.total_bytes)),
                    h.map(|h| &h.mem),
                    BRASS,
                ),
            ]
            .spacing(20)
            .width(Fill)
            .into(),
            _ => container(
                text(if running { "Sampling usage…" } else { "Not running" })
                    .size(13)
                    .color(MUTED),
            )
            .width(Fill)
            .into(),
        };

        let mut ports = row![].spacing(5);
        for p in m.auto_ports.iter().flat_map(|a| &a.ports) {
            let active = self
                .forwards
                .iter()
                .find(|f| f.vault == v.name && f.name == m.name && f.vm == p.host);
            let chip = button(text(p.guest.to_string()).size(12).font(MONO))
                .padding([3, 7])
                .style(port_chip(active.is_some()));
            let (chip, hint) = match active {
                Some(f) => (
                    chip.on_press(Message::OpenUrl(format!("http://127.0.0.1:{}/", f.host))),
                    format!("Open http://127.0.0.1:{}/", f.host),
                ),
                None => (
                    chip.on_press_maybe(
                        running
                            .then(|| {
                                self.act(Action::Forward {
                                    vault: v.name.clone(),
                                    name: m.name.clone(),
                                    host: p.guest,
                                    vm: p.host,
                                })
                            })
                            .flatten(),
                    ),
                    if running {
                        format!("Forward to 127.0.0.1:{}", p.guest)
                    } else {
                        "Start the workspace to forward".into()
                    },
                ),
            };
            ports = ports.push(tooltip(chip, tip(hint), tooltip::Position::Top));
        }
        let has_ports = m.auto_ports.as_ref().is_some_and(|a| !a.ports.is_empty());
        let ports: El<'a> = if has_ports {
            row![text("Ports").size(12).color(MUTED), ports.wrap().vertical_spacing(5)]
                .spacing(8)
                .align_y(Center)
                .into()
        } else {
            text("No published ports").size(12).color(MUTED).into()
        };
        let identity = column![identity, ports].spacing(10).width(300);

        let more = tooltip(
            button(icon(Icon::More, 16.0, INK))
                .padding(7)
                .style(quiet)
                .on_press(Message::ToggleMore(format!("{}/{}", v.name, m.name))),
            tip("More actions".into()),
            tooltip::Position::Top,
        );
        let logs = tooltip(
            button(icon(Icon::Logs, 16.0, INK))
                .padding(7)
                .style(quiet)
                .on_press_maybe(self.act(Action::Logs(vn.clone(), mn.clone()))),
            tip("Show logs".into()),
            tooltip::Position::Top,
        );
        let actions = if running {
            row![
                labeled(Icon::Terminal, "Terminal", SURFACE)
                    .style(primary)
                    .on_press_maybe(self.act(Action::Terminal(vn.clone(), mn.clone()))),
                logs,
                tooltip(
                    button(icon(Icon::Pause, 16.0, INK))
                        .padding(7)
                        .style(quiet)
                        .on_press_maybe(self.act(Action::Pause(vn.clone(), mn.clone()))),
                    tip("Pause: save memory and disk, then stop".into()),
                    tooltip::Position::Top,
                ),
                tooltip(
                    button(icon(Icon::Stop, 16.0, INK))
                        .padding(7)
                        .style(quiet)
                        .on_press_maybe(self.act(Action::Stop(vn, mn))),
                    tip("Stop workspace".into()),
                    tooltip::Position::Top,
                ),
                more,
            ]
        } else {
            // A paused workspace continues where it left off; anything else boots fresh.
            let start = if m.state.contains("paus") {
                labeled(Icon::Play, "Resume", SURFACE)
                    .style(primary)
                    .on_press_maybe(self.act(Action::Resume(vn.clone(), mn.clone())))
            } else {
                labeled(Icon::Play, "Start", SURFACE)
                    .style(primary)
                    .on_press_maybe(self.act(Action::Start(vn.clone(), mn.clone())))
            };
            row![
                start,
                logs,
                tooltip(
                    button(icon(Icon::Trash, 16.0, DANGER))
                        .padding(7)
                        .style(quiet_danger)
                        .on_press_maybe(self.act(Action::Delete(vn, mn))),
                    tip("Delete workspace".into()),
                    tooltip::Position::Top,
                ),
                more,
            ]
        };

        row![identity, usage, actions.spacing(6).align_y(Center)]
            .spacing(28)
            .padding([18, 0])
            .align_y(Center)
            .into()
    }

    /// The "More actions" panel under a workspace row: the less frequent smolvm commands.
    fn view_details<'a>(&'a self, v: &'a Vault, m: &'a Machine) -> El<'a> {
        let running = m.running();
        let (vn, mn) = (v.name.clone(), m.name.clone());
        let i = &self.inputs;

        let mut sections = row![].spacing(36).width(Fill);
        if running {
            sections = sections
                .push(section(
                    "Resources",
                    "CPUs can go up or down; memory can only grow.",
                    row![
                        input_field("CPUs", &m.cpus.to_string(), &i.cpus, Field::Cpus, 70.0),
                        input_field("Memory (MiB)", &m.memory_mib.to_string(), &i.mem, Field::Mem, 110.0),
                        quiet_button(
                            Icon::Settings,
                            "Resize",
                            self.act(Action::Resize(vn.clone(), mn.clone()))
                        ),
                    ],
                ))
                .push(section(
                    "Forward a port",
                    "Any published guest port, to any free host port.",
                    row![
                        input_field("Host port", "8000", &i.fw_host, Field::FwHost, 90.0),
                        input_field("Guest port", "same", &i.fw_guest, Field::FwGuest, 90.0),
                        quiet_button(
                            Icon::Forward,
                            "Forward",
                            self.act(Action::ForwardCustom(vn.clone(), mn.clone()))
                        ),
                    ],
                ))
                .push(section(
                    "Markdown preview",
                    "Renders a file or folder under /root in your browser.",
                    row![
                        input_field("Path", "README.md", &i.md_path, Field::MdPath, 170.0),
                        input_field("Port", "6419", &i.md_port, Field::MdPort, 70.0),
                        quiet_button(
                            Icon::Document,
                            "Open",
                            self.act(Action::Markdown(vn.clone(), mn.clone()))
                        ),
                    ],
                ));
        } else {
            sections = sections.push(section(
                "Saved session",
                "Continues a paused workspace exactly where it stopped.",
                row![quiet_button(
                    Icon::Play,
                    "Resume",
                    self.act(Action::Resume(vn.clone(), mn.clone()))
                )],
            ));
        }
        sections = sections.push(section(
            "Network and images",
            "Refused outbound connections, and the image cache on the workspace's disk.",
            row![
                quiet_button(
                    Icon::Shield,
                    "Egress denials",
                    self.act(Action::Egress(vn.clone(), mn.clone()))
                ),
                quiet_button(
                    Icon::Package,
                    "Image cache",
                    self.act(Action::Images(vn.clone(), mn.clone()))
                ),
                quiet_button(
                    Icon::Trash,
                    "Prune unused",
                    self.act(Action::Prune(vn.clone(), mn.clone()))
                ),
                button(
                    row![
                        icon(Icon::Trash, 15.0, DANGER),
                        text("Remove all images").size(13).font(sans(Weight::Medium))
                    ]
                    .spacing(6)
                    .align_y(Center)
                )
                .padding([6, 12])
                .style(quiet_danger)
                .on_press_maybe(self.act(Action::PruneAll(vn, mn))),
            ],
        ));

        container(sections.wrap().vertical_spacing(18))
            .padding(18)
            .width(Fill)
            .style(|_| container::Style {
                background: Some(SURFACE.into()),
                border: outline(LINE, 10.0),
                ..container::Style::default()
            })
            .into()
    }

    fn view_vault_settings(&self) -> El<'_> {
        let v = self.selected.clone().unwrap_or_default();
        let i = &self.inputs;
        form(
            format!("Settings for {v}"),
            column![
                section(
                    "Grow",
                    "Adds space to the encrypted file; workspaces keep running. It cannot shrink later.",
                    row![
                        input_field("Add or set size", "+10G", &i.grow_size, Field::GrowSize, 120.0),
                        secret_field(
                            "Passphrase",
                            &i.grow_pass,
                            Field::GrowPass,
                            Some(Message::Request(Action::Grow(v.clone())))
                        ),
                        quiet_button(Icon::Plus, "Grow vault", self.act(Action::Grow(v.clone()))),
                    ],
                ),
                section(
                    "Change passphrase",
                    "The old passphrase stops working immediately. Workspaces keep running.",
                    row![
                        secret_field("Current passphrase", &i.pw_old, Field::PwOld, None),
                        secret_field("New passphrase", &i.pw_new, Field::PwNew, None),
                        secret_field(
                            "Repeat new passphrase",
                            &i.pw_new2,
                            Field::PwNew2,
                            Some(Message::Request(Action::Passwd(v.clone())))
                        ),
                        quiet_button(Icon::Lock, "Change passphrase", self.act(Action::Passwd(v))),
                    ],
                ),
            ]
            .spacing(22),
            None,
        )
    }

    // ----- forms -----

    fn view_new_workspace(&self) -> El<'_> {
        let vault = self.selected.clone().unwrap_or_default();
        form(
            format!("New workspace in {vault}"),
            column![
                row![
                    labeled_field(
                        "Name",
                        text_input("", &self.new_name)
                            .on_input(Message::NewName)
                            .on_submit(Message::Request(Action::Create)),
                        180.0
                    ),
                    // Placeholders are smolws/smolvm's real defaults, used when a field is left empty.
                    labeled_field(
                        "Image",
                        text_input("debian:trixie", &self.new_image).on_input(Message::NewImage),
                        220.0
                    ),
                    labeled_field("CPUs", text_input("4", &self.new_cpus).on_input(Message::NewCpus), 80.0),
                    labeled_field(
                        "Memory (MiB)",
                        text_input("8192", &self.new_mem).on_input(Message::NewMem),
                        120.0
                    ),
                ]
                .spacing(12)
                .wrap(),
                iced::widget::checkbox(self.new_net)
                    .label("Network access, routed only through the VPN")
                    .text_size(13)
                    .on_toggle(Message::NewNet),
            ]
            .spacing(12),
            Some(
                labeled(Icon::Plus, "Create workspace", SURFACE)
                    .style(primary)
                    .on_press_maybe(self.act(Action::Create)),
            ),
        )
    }

    fn view_new_vault(&self) -> El<'_> {
        form(
            "New vault".into(),
            column![
                row![
                    labeled_field(
                        "Name",
                        text_input("laboratory", &self.nv_name).on_input(Message::VaultName),
                        180.0
                    ),
                    labeled_field(
                        "Size",
                        text_input("40G", &self.nv_size).on_input(Message::VaultSize),
                        90.0
                    ),
                    labeled_field(
                        "Passphrase",
                        text_input("", &self.nv_pass).secure(true).on_input(Message::VaultPass),
                        200.0
                    ),
                    labeled_field(
                        "Repeat passphrase",
                        text_input("", &self.nv_pass2)
                            .secure(true)
                            .on_input(Message::VaultPass2)
                            .on_submit(Message::Request(Action::CreateVault)),
                        200.0,
                    ),
                ]
                .spacing(12)
                .wrap(),
                text("The full size is reserved on this disk now. A forgotten passphrase cannot be recovered.")
                    .size(12)
                    .color(MUTED),
            ]
            .spacing(12),
            Some(
                labeled(Icon::Lock, "Create vault", SURFACE)
                    .style(primary)
                    .on_press_maybe(self.act(Action::CreateVault)),
            ),
        )
    }

    // ----- activity -----

    fn view_activity(&self) -> El<'_> {
        let Some(o) = &self.output else { return space().into() };
        let (status, color) = if self.busy.is_some() {
            ("Running", TRACE)
        } else if o.failed {
            ("Failed", DANGER)
        } else {
            ("Done", RUN)
        };
        let bar = row![
            text(status).size(13).font(sans(Weight::Semibold)).color(color),
            text(&o.title).size(12).font(MONO).color(MUTED),
            space::horizontal(),
            button(
                text(if self.activity_open {
                    "Hide output"
                } else {
                    "Show output"
                })
                .size(12)
            )
            .padding([4, 8])
            .style(bare)
            .on_press(Message::ToggleActivity),
            tooltip(
                button(icon(Icon::Close, 14.0, MUTED))
                    .padding(5)
                    .style(bare)
                    .on_press(Message::CloseOutput),
                tip("Dismiss".into()),
                tooltip::Position::Left,
            ),
        ]
        .spacing(12)
        .align_y(Center);
        let mut col = column![bar].spacing(8);
        if self.activity_open {
            let body = if o.text.trim().is_empty() {
                "(no output)"
            } else {
                o.text.as_str()
            };
            col = col.push(
                scrollable(
                    text(body)
                        .size(12)
                        .font(MONO)
                        .color(if o.failed { DANGER } else { INK }),
                )
                .height(Length::Fixed(170.0))
                .width(Fill),
            );
        }
        container(col)
            .padding([10, 28])
            .width(Fill)
            .style(|_| container::Style {
                background: Some(SURFACE.into()),
                border: Border {
                    color: LINE,
                    width: 1.0,
                    radius: 0.0.into(),
                },
                ..container::Style::default()
            })
            .into()
    }
}

fn notice<'a>(message: String) -> El<'a> {
    container(
        row![icon(Icon::Alert, 16.0, DANGER), text(message).size(13).color(DANGER)]
            .spacing(8)
            .align_y(Center),
    )
    .padding([0, 28])
    .into()
}

/// A titled group in a panel: what it does in one line, then its fields and buttons in a row.
fn section<'a>(title: &'a str, hint: &'a str, controls: iced::widget::Row<'a, Message>) -> El<'a> {
    column![
        text(title).size(13).font(sans(Weight::Semibold)).color(INK),
        text(hint).size(12).color(MUTED),
        controls.spacing(10).align_y(iced::Bottom),
    ]
    .spacing(6)
    .into()
}

fn input_field<'a>(label: &'a str, placeholder: &str, value: &'a str, f: Field, width: f32) -> El<'a> {
    labeled_field(
        label,
        text_input(placeholder, value).on_input(move |s| Message::Input(f, s)),
        width,
    )
}

fn secret_field<'a>(label: &'a str, value: &'a str, f: Field, submit: Option<Message>) -> El<'a> {
    labeled_field(
        label,
        text_input("", value)
            .secure(true)
            .on_input(move |s| Message::Input(f, s))
            .on_submit_maybe(submit),
        170.0,
    )
}

fn quiet_button<'a>(i: Icon, label: &'a str, on_press: Option<Message>) -> El<'a> {
    labeled(i, label, INK).style(quiet).on_press_maybe(on_press).into()
}

fn form<'a>(title: String, fields: impl Into<El<'a>>, submit: Option<button::Button<'a, Message>>) -> El<'a> {
    container(
        container(
            column![
                row![
                    text(title).size(15).font(sans(Weight::Semibold)).color(INK),
                    space::horizontal(),
                    tooltip(
                        button(icon(Icon::Close, 15.0, MUTED))
                            .padding(5)
                            .style(bare)
                            .on_press(Message::ClosePanel),
                        tip("Close".into()),
                        tooltip::Position::Left,
                    ),
                ]
                .align_y(Center),
                fields.into(),
                submit.map(Element::from),
            ]
            .spacing(14),
        )
        .padding(18)
        .width(Fill)
        .style(|_| container::Style {
            background: Some(SURFACE.into()),
            border: outline(LINE, 10.0),
            shadow: Shadow {
                color: Color::BLACK.scale_alpha(0.35),
                offset: Vector::new(0.0, 4.0),
                blur_radius: 14.0,
            },
            ..container::Style::default()
        }),
    )
    .padding(iced::Padding {
        top: 0.0,
        right: 28.0,
        bottom: 16.0,
        left: 28.0,
    })
    .into()
}

fn labeled_field<'a>(label: &'a str, input: text_input::TextInput<'a, Message>, width: f32) -> El<'a> {
    column![
        text(label).size(12).font(sans(Weight::Medium)).color(MUTED),
        input.size(14).padding([7, 10]).width(width).style(field),
    ]
    .spacing(5)
    .into()
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// "20G" / "149M" / "156K" from `smolws vaults` into bytes, for the capacity bar.
fn parse_size(s: &str) -> f32 {
    let (num, unit) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len()));
    let n: f32 = num.parse().unwrap_or(0.0);
    n * match unit.chars().next() {
        Some('K') => 1e3,
        Some('M') => 1e6,
        Some('G') => 1e9,
        Some('T') => 1e12,
        _ => 1.0,
    }
}
