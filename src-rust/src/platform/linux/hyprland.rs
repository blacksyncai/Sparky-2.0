//! Hyprland's IPC sockets: the window list, focus, the cursor and the event
//! stream. Wayland hides other applications' windows from ordinary clients,
//! so this is where Hover learns what is in front and where it is.
use crate::model::{Rect, WindowInfo};
use anyhow::{bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize};
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

pub(super) struct Hyprland {
    dir: PathBuf,
    lua: OnceLock<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Client {
    pub address: String,
    pub mapped: bool,
    pub hidden: bool,
    pub visible: Option<bool>,
    pub at: [f64; 2],
    pub size: [f64; 2],
    pub workspace: Workspace,
    pub floating: bool,
    pub pinned: bool,
    pub fullscreen: u8,
    pub monitor: i64,
    pub class: String,
    pub initial_class: String,
    pub title: String,
    pub pid: i64,
    pub focus_history_id: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Workspace {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Monitor {
    pub id: i64,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub transform: u8,
    pub disabled: bool,
    pub focused: bool,
    pub reserved: [f64; 4],
    pub active_workspace: Workspace,
    pub special_workspace: Workspace,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Layer {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub namespace: String,
    pub pid: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Levels {
    levels: HashMap<String, Vec<Layer>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub main: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Devices {
    keyboards: Vec<Keyboard>,
}

#[derive(Deserialize)]
struct Cursor {
    x: f64,
    y: f64,
}

impl Client {
    pub fn id(&self) -> u64 {
        u64::from_str_radix(self.address.trim_start_matches("0x"), 16).unwrap_or(0)
    }
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.at[0],
            y: self.at[1],
            w: self.size[0],
            h: self.size[1],
        }
    }
    /// Drawn on a workspace someone can see. Grouped tabs behind the current
    /// one and windows on hidden workspaces are listed but show nothing.
    pub fn shown(&self, monitors: &[Monitor]) -> bool {
        self.mapped
            && !self.hidden
            && self.visible.unwrap_or_else(|| {
                self.pinned
                    || monitors.iter().any(|m| {
                        m.active_workspace.id == self.workspace.id
                            || (m.special_workspace.id != 0
                                && m.special_workspace.id == self.workspace.id)
                    })
            })
    }
    pub fn info(&self) -> WindowInfo {
        WindowInfo {
            id: self.id(),
            pid: self.pid.max(0) as u32,
            app: app_name(&self.class, &self.initial_class),
            title: self.title.clone(),
            bounds: self.rect(),
        }
    }
}

impl Monitor {
    /// The area this monitor covers in layout coordinates, which are logical
    /// pixels. Hyprland reports the mode in physical pixels.
    pub fn rect(&self) -> Rect {
        let scale = if self.scale > 0. { self.scale } else { 1. };
        let (w, h) = if self.transform % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        Rect {
            x: self.x,
            y: self.y,
            w: (w / scale).round(),
            h: (h / scale).round(),
        }
    }
}

/// The friendly application name the rest of Hover expects (`Google Chrome`,
/// `Firefox`), from the Wayland app id or X11 class.
pub(super) fn app_name(class: &str, initial: &str) -> String {
    let id = if class.is_empty() { initial } else { class };
    let lower = id.to_ascii_lowercase();
    let known = match lower.as_str() {
        "google-chrome"
        | "google-chrome-stable"
        | "google-chrome-beta"
        | "google-chrome-unstable" => "Google Chrome",
        "chromium" | "chromium-browser" | "org.chromium.chromium" => "Chromium",
        "firefox" | "org.mozilla.firefox" | "firefox-esr" | "firefox-developer-edition" => {
            "Firefox"
        }
        "brave-browser" | "brave" | "com.brave.browser" => "Brave Browser",
        "microsoft-edge" | "microsoft-edge-stable" | "com.microsoft.edge" => "Microsoft Edge",
        "vivaldi-stable" | "vivaldi" => "Vivaldi",
        "zen" | "zen-browser" | "app.zen_browser.zen" => "Zen",
        "opera" => "Opera",
        _ => "",
    };
    if known.is_empty() {
        id.to_owned()
    } else {
        known.to_owned()
    }
}

/// Whether another surface may be drawn over part of `target`. Hyprland does
/// not report a stacking order, so this assumes the worst for anything that
/// can float above: pinned, fullscreen, and any other floating window (even
/// when `target` is also floating, because stacking order between two floats
/// is uncertain), plus top or overlay layers.
pub(super) fn covered(
    target: &Client,
    area: Rect,
    clients: &[Client],
    monitors: &[Monitor],
    layers: &[Layer],
) -> bool {
    let overlaps = |r: Rect| {
        r.w >= 1.
            && r.h >= 1.
            && r.x < area.x + area.w
            && r.x + r.w > area.x
            && r.y < area.y + area.h
            && r.y + r.h > area.y
    };
    let windows = clients.iter().any(|c| {
        c.address != target.address
            && c.shown(monitors)
            && overlaps(c.rect())
            && (c.pinned || c.fullscreen > 0 || c.floating)
    });
    windows
        || layers.iter().any(|l| {
            overlaps(Rect {
                x: l.x,
                y: l.y,
                w: l.w,
                h: l.h,
            })
        })
}

/// The smallest rectangle that holds every enabled monitor.
pub(super) fn layout(monitors: &[Monitor]) -> Option<Rect> {
    let rects: Vec<Rect> = monitors
        .iter()
        .filter(|m| !m.disabled)
        .map(Monitor::rect)
        .filter(|r| r.valid())
        .collect();
    let x = rects.iter().map(|r| r.x).reduce(f64::min)?;
    let y = rects.iter().map(|r| r.y).reduce(f64::min)?;
    let right = rects.iter().map(|r| r.x + r.w).reduce(f64::max)?;
    let bottom = rects.iter().map(|r| r.y + r.h).reduce(f64::max)?;
    Some(Rect {
        x,
        y,
        w: right - x,
        h: bottom - y,
    })
}

/// The window in front for desktop control: the focused one, or the most
/// recently focused visible window when Hover itself has focus.
pub(super) fn foreground(clients: &[Client], monitors: &[Monitor], own_pid: u32) -> Option<Client> {
    let mut shown: Vec<&Client> = clients
        .iter()
        .filter(|c| {
            c.shown(monitors)
                && c.pid > 0
                && c.pid as u32 != own_pid
                && c.size[0] > 96.
                && c.size[1] > 60.
        })
        .collect();
    shown.sort_by_key(|c| c.focus_history_id);
    shown.first().map(|c| (*c).clone())
}

/// Hyprland 0.55 and later evaluate Lua; older releases use the classic syntax.
fn dispatch_text(lua: bool, kind: Dispatch) -> String {
    match (lua, kind) {
        (true, Dispatch::Focus(address)) => {
            format!("eval hl.dispatch(hl.dsp.focus({{window=\"address:0x{address:x}\"}}))")
        }
        (false, Dispatch::Focus(address)) => format!("dispatch focuswindow address:0x{address:x}"),
        (true, Dispatch::Cursor(x, y)) => {
            format!("eval hl.dispatch(hl.dsp.cursor.move({{x={x},y={y}}}))")
        }
        (false, Dispatch::Cursor(x, y)) => format!("dispatch movecursor {x} {y}"),
    }
}

#[derive(Clone, Copy)]
enum Dispatch {
    Focus(u64),
    Cursor(i64, i64),
}

/// Key presses for takeover. Only "Escape or not" and the event's timestamp
/// leave the compositor, never which key, because every socket2 listener sees
/// them. Hover stamps each synthetic key with a time it chose, so it can tell
/// its own keys from anything else exactly. The subscription removes itself
/// when Hover stops refreshing its deadline, and announces itself with the
/// nonce Hover passed so Hover knows the event stream is delivering.
fn key_watch(nonce: u64) -> String {
    format!(
        r#"if __hover_takeover then __hover_takeover:remove() end
__hover_deadline = os.time() + 6
__hover_takeover = hl.on("input.keyboard.key", function(code, time, pressed)
  if os.time() > __hover_deadline then
    if __hover_takeover then __hover_takeover:remove() end
    __hover_takeover = nil
    return
  end
  if pressed == 1 or pressed == true then
    local stamp = string.format("%d", math.floor(tonumber(time) or 0) % 4294967296)
    hl.dispatch(hl.dsp.event((code == 9 and "hover-takeover>esc>" or "hover-takeover>key>") .. stamp))
  end
end)
hl.dispatch(hl.dsp.event("hover-takeover>armed>{nonce}"))"#
    )
}

const HOVER_RULE: &str = r#"hl.window_rule({name="hover-surfaces", match={title="^Sparky (widget|confirm)$"}, float=true, pin=true})"#;

/// A line from socket2 that matters to takeover.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Signal {
    /// A key press and the timestamp it carried, if readable.
    Escape(Option<u32>),
    Key(Option<u32>),
    /// The key subscription with this nonce is installed and delivering.
    Armed(u64),
    Other,
}

pub(super) fn signal(line: &str) -> Signal {
    let Some(event) = line
        .strip_prefix("custom>>")
        .and_then(|e| e.strip_prefix("hover-takeover>"))
    else {
        return Signal::Other;
    };
    let parsed = event.split_once('>').and_then(|(kind, value)| {
        Some(match kind {
            "esc" => Signal::Escape(Some(value.parse().ok()?)),
            "key" => Signal::Key(Some(value.parse().ok()?)),
            "armed" => Signal::Armed(value.parse().ok()?),
            _ => return None,
        })
    });
    // A takeover line Hover cannot read is still a key press.
    match parsed {
        Some(signal) => signal,
        None if event.starts_with("esc") => Signal::Escape(None),
        None if event.starts_with("key") => Signal::Key(None),
        None => Signal::Other,
    }
}

impl Hyprland {
    pub fn detect() -> Option<Self> {
        if super::super::linux_session() != "hyprland" {
            return None;
        }
        let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        if !signature
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let dir = PathBuf::from(runtime).join("hypr").join(signature);
        dir.join(".socket.sock").exists().then_some(Self {
            dir,
            lua: OnceLock::new(),
        })
    }
    fn request(&self, body: &str) -> Result<String> {
        let mut stream = UnixStream::connect(self.dir.join(".socket.sock"))
            .context("Hyprland is not answering")?;
        stream.set_read_timeout(Some(Duration::from_millis(1500)))?;
        stream.set_write_timeout(Some(Duration::from_millis(500)))?;
        stream.write_all(body.as_bytes())?;
        let mut reply = String::new();
        const LIMIT: u64 = 8 * 1024 * 1024;
        stream.take(LIMIT + 1).read_to_string(&mut reply)?;
        ensure!(reply.len() as u64 <= LIMIT, "Compositor reply too large");
        Ok(reply)
    }
    fn query<T: DeserializeOwned>(&self, what: &str) -> Result<T> {
        let reply = self.request(&format!("j/{what}"))?;
        serde_json::from_str(&reply)
            .with_context(|| format!("Hyprland sent an unexpected {what} reply"))
    }
    fn command(&self, body: &str) -> Result<()> {
        let reply = self.request(body)?;
        ensure!(reply.trim() == "ok", "Hyprland refused the request");
        Ok(())
    }
    pub fn lua(&self) -> bool {
        *self.lua.get_or_init(|| {
            self.request("eval return true")
                .is_ok_and(|r| r.trim() == "ok")
        })
    }
    pub fn clients(&self) -> Result<Vec<Client>> {
        self.query("clients")
    }
    pub fn monitors(&self) -> Result<Vec<Monitor>> {
        self.query("monitors")
    }
    pub fn layers(&self) -> Result<Vec<Layer>> {
        let all: HashMap<String, Levels> = self.query("layers")?;
        Ok(all
            .into_values()
            .flat_map(|m| m.levels.into_iter())
            .filter(|(level, _)| level == "2" || level == "3")
            .flat_map(|(_, layers)| layers)
            .collect())
    }
    /// The focused window, or `None` when focus is on a layer or nothing.
    pub fn active(&self) -> Result<Option<Client>> {
        let client: Client = self.query("activewindow")?;
        Ok((!client.address.is_empty() && client.address != "0x0").then_some(client))
    }
    /// The layout of the main physical keyboard.
    pub fn keyboard(&self) -> Keyboard {
        self.query::<Devices>("devices")
            .ok()
            .and_then(|d| d.keyboards.into_iter().find(|k| k.main))
            .unwrap_or_default()
    }
    pub fn cursor(&self) -> Result<(f64, f64)> {
        let c: Cursor = self.query("cursorpos")?;
        Ok((c.x, c.y))
    }
    pub fn focus(&self, id: u64) -> Result<()> {
        self.command(&dispatch_text(self.lua(), Dispatch::Focus(id)))
    }
    #[cfg(feature = "desktop")]
    pub fn move_widget(&self, id: u64, pid: u32, x: i32, y: i32) -> Result<()> {
        // Only numeric arguments enter Lua. Check ownership again inside the
        // compositor, with no fallback to an unguarded delayed dispatcher.
        self.command(&format!(r#"eval local w=hl.get_window("address:0x{id:x}") if w and w.pid=={pid} and w.title=="Sparky widget" and w.floating and w.mapped and not w.hidden then hl.dispatch(hl.dsp.window.move({{x={x},y={y},relative=false,window="address:0x{id:x}"}})) end"#))
    }
    pub fn move_cursor(&self, x: f64, y: f64) -> Result<()> {
        self.command(&dispatch_text(
            self.lua(),
            Dispatch::Cursor(x.round() as i64, y.round() as i64),
        ))
    }
    pub fn events(&self) -> Result<UnixStream> {
        UnixStream::connect(self.dir.join(".socket2.sock"))
            .context("Hyprland's event socket is unavailable")
    }
    /// Installs the key subscription, which announces `nonce` on the event
    /// socket once it is live. Returns false where the compositor cannot run
    /// one.
    pub fn watch_keys(&self, nonce: u64) -> Result<bool> {
        if !self.lua() {
            return Ok(false);
        }
        self.command(&format!("eval {}", key_watch(nonce)))?;
        Ok(true)
    }
    /// Extends the subscription's deadline, failing if it is gone.
    pub fn refresh_keys(&self) -> Result<()> {
        if !self.lua() {
            bail!("Key events need Hyprland 0.55 or later");
        }
        self.command("eval if __hover_takeover and __hover_takeover:is_active() then __hover_deadline = os.time() + 6 else error('stopped') end")
    }
    /// Hover's bar and review card float above the layout instead of
    /// reflowing the windows it is about to control.
    pub fn float_hover_windows(&self) -> Result<()> {
        if self.lua() {
            self.command(&format!("eval {HOVER_RULE}"))
        } else {
            self.command("keyword windowrulev2 float,title:^Sparky (widget|confirm)$")?;
            self.command("keyword windowrulev2 pin,title:^Sparky (widget|confirm)$")
        }
    }
    pub fn unwatch_keys(&self) {
        if self.lua() {
            let _ = self.command("eval if __hover_takeover then __hover_takeover:remove() end __hover_takeover = nil");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENTS: &str = r#"[
      {"address":"0x55aa","mapped":true,"hidden":false,"at":[0,0],"size":[1200,800],
       "workspace":{"id":1,"name":"1"},"floating":false,"monitor":0,"class":"google-chrome",
       "title":"Inbox","pid":40,"pinned":false,"fullscreen":0,"focusHistoryID":0},
      {"address":"0x55bb","mapped":true,"hidden":false,"at":[300,200],"size":[400,300],
       "workspace":{"id":1,"name":"1"},"floating":true,"monitor":0,"class":"pavucontrol",
       "title":"Volume","pid":41,"pinned":false,"fullscreen":0,"focusHistoryID":1},
      {"address":"0x55cc","mapped":true,"hidden":true,"at":[0,0],"size":[1200,800],
       "workspace":{"id":1,"name":"1"},"floating":false,"monitor":0,"class":"foot",
       "title":"grouped","pid":42,"focusHistoryID":2},
      {"address":"0x55dd","mapped":true,"hidden":false,"at":[0,0],"size":[1200,800],
       "workspace":{"id":4,"name":"4"},"floating":true,"monitor":0,"class":"mpv",
       "title":"other workspace","pid":43,"focusHistoryID":3}
    ]"#;
    const MONITORS: &str = r#"[
      {"id":0,"name":"DP-1","x":0,"y":0,"width":2400,"height":1600,"scale":2.0,"transform":0,
       "activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":0,"name":""}},
      {"id":1,"name":"DP-2","x":1200,"y":0,"width":1080,"height":1920,"scale":1.0,"transform":1,
       "activeWorkspace":{"id":2,"name":"2"},"specialWorkspace":{"id":0,"name":""}}
    ]"#;

    fn fixtures() -> (Vec<Client>, Vec<Monitor>) {
        (
            serde_json::from_str(CLIENTS).unwrap(),
            serde_json::from_str(MONITORS).unwrap(),
        )
    }

    #[test]
    fn window_identity_comes_from_the_address_and_names_match_the_rest_of_hover() {
        let (clients, _) = fixtures();
        let info = clients[0].info();
        assert_eq!(info.id, 0x55aa);
        assert_eq!(info.app, "Google Chrome");
        assert!(crate::navigation::is_browser(&info.app));
        assert_eq!(app_name("", "org.mozilla.firefox"), "Firefox");
        assert_eq!(app_name("Brave-browser", ""), "Brave Browser");
        assert_eq!(app_name("org.gnome.Nautilus", ""), "org.gnome.Nautilus");
    }

    #[test]
    fn only_surfaces_that_can_draw_above_the_target_cover_it() {
        let (clients, monitors) = fixtures();
        let target = &clients[0];
        // A floating window above a tiled browser covers the middle.
        assert!(covered(target, target.rect(), &clients, &monitors, &[]));
        // A corner it does not reach is clear.
        let corner = Rect {
            x: 10.,
            y: 10.,
            w: 50.,
            h: 50.,
        };
        assert!(!covered(target, corner, &clients, &monitors, &[]));
        // A hidden group tab and a window on a hidden workspace cover nothing.
        let without_float: Vec<Client> = clients
            .iter()
            .filter(|c| c.address != "0x55bb")
            .cloned()
            .collect();
        assert!(!covered(
            target,
            target.rect(),
            &without_float,
            &monitors,
            &[]
        ));
        // Two overlapping floating windows have uncertain stacking order in
        // Hyprland IPC, so coverage fails closed and treats them as covered.
        let floating = Client {
            floating: true,
            ..clients[0].clone()
        };
        assert!(covered(
            &floating,
            floating.rect(),
            &clients,
            &monitors,
            &[]
        ));
        // A non-overlapping corner of the floating window is still clear.
        assert!(!covered(&floating, corner, &clients, &monitors, &[]));
        let pinned = Client {
            pinned: true,
            ..clients[1].clone()
        };
        assert!(covered(
            &floating,
            floating.rect(),
            &[floating.clone(), pinned],
            &monitors,
            &[]
        ));
        // A notification on the overlay layer covers what it overlaps.
        let toast = Layer {
            x: 900.,
            y: 20.,
            w: 280.,
            h: 90.,
            namespace: "notifications".into(),
            pid: 9,
        };
        assert!(covered(
            target,
            Rect {
                x: 1000.,
                y: 50.,
                w: 20.,
                h: 20.
            },
            &without_float,
            &monitors,
            &[toast]
        ));
    }

    #[test]
    fn layout_uses_logical_pixels_and_rotated_monitors() {
        let (_, monitors) = fixtures();
        assert_eq!(
            monitors[0].rect(),
            Rect {
                x: 0.,
                y: 0.,
                w: 1200.,
                h: 800.
            }
        );
        assert_eq!(
            monitors[1].rect(),
            Rect {
                x: 1200.,
                y: 0.,
                w: 1920.,
                h: 1080.
            }
        );
        assert_eq!(
            layout(&monitors),
            Some(Rect {
                x: 0.,
                y: 0.,
                w: 3120.,
                h: 1080.
            })
        );
        assert_eq!(layout(&[]), None);
    }

    #[test]
    fn the_foreground_skips_hover_and_windows_nobody_can_see() {
        let (clients, monitors) = fixtures();
        assert_eq!(
            foreground(&clients, &monitors, 1).unwrap().address,
            "0x55aa"
        );
        assert_eq!(
            foreground(&clients, &monitors, 40).unwrap().address,
            "0x55bb"
        );
        assert!(foreground(&clients[2..], &monitors, 1).is_none());
    }

    #[test]
    fn dispatches_use_the_running_compositors_syntax() {
        assert_eq!(
            dispatch_text(true, Dispatch::Focus(0x55aa)),
            "eval hl.dispatch(hl.dsp.focus({window=\"address:0x55aa\"}))"
        );
        assert_eq!(
            dispatch_text(false, Dispatch::Focus(0x55aa)),
            "dispatch focuswindow address:0x55aa"
        );
        assert_eq!(
            dispatch_text(true, Dispatch::Cursor(-5, 9)),
            "eval hl.dispatch(hl.dsp.cursor.move({x=-5,y=9}))"
        );
        assert_eq!(
            dispatch_text(false, Dispatch::Cursor(3, 4)),
            "dispatch movecursor 3 4"
        );
    }

    #[test]
    fn takeover_events_reveal_only_escape_or_another_key() {
        assert_eq!(
            signal("custom>>hover-takeover>esc>41"),
            Signal::Escape(Some(41))
        );
        assert_eq!(
            signal("custom>>hover-takeover>key>4294967295"),
            Signal::Key(Some(u32::MAX))
        );
        assert_eq!(signal("custom>>hover-takeover>armed>7"), Signal::Armed(7));
        assert_eq!(signal("activewindow>>foot,~"), Signal::Other);
        assert_eq!(signal("custom>>other>key>1"), Signal::Other);
        // A garbled takeover line is still treated as a key press.
        assert_eq!(signal("custom>>hover-takeover>key>x"), Signal::Key(None));
        assert_eq!(signal("custom>>hover-takeover>esc"), Signal::Escape(None));
        let watch = key_watch(7);
        assert!(!watch.contains("tostring(code)"));
        assert!(watch.contains("hover-takeover>armed>7"));
    }
}
