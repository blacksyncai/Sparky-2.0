//! Keep the top edge steady during a Hyprland widget resize. A move is
//! optional and is abandoned on a new resize, drag, timeout or identity change.
use super::hyprland::{Client, Monitor};

fn widget(clients: &[Client], pid: u32) -> Option<&Client> {
    let mut found = clients.iter().filter(|c| {
        c.pid == i64::from(pid)
            && c.title == "Sparky widget"
            && c.id() != 0
            && c.mapped
            && !c.hidden
            && c.visible != Some(false)
            && c.floating
            && c.rect().valid()
    });
    let w = found.next()?;
    found.next().is_none().then_some(w)
}

fn position(w: &Client, m: &Monitor, size: [f64; 2], reset: bool) -> Option<(i32, i32)> {
    let area = m.rect();
    if m.disabled || !area.valid() || m.reserved.iter().any(|v| !v.is_finite() || *v < 0.) {
        return None;
    }
    let [left, top, right, bottom] = m.reserved;
    let [width, height] = size;
    let min_x = area.x + left + 8.;
    let min_y = area.y + top + 8.;
    let max_x = area.x + area.w - right - width - 8.;
    let max_y = area.y + area.h - bottom - height - 8.;
    if min_x > max_x || min_y > max_y {
        return None;
    }
    let (x, y) = if reset {
        ((min_x + max_x) / 2., area.y + (top + 18.).max(44.))
    } else {
        (w.rect().center().0 - width / 2., w.at[1])
    };
    Some((
        x.clamp(min_x, max_x).round() as i32,
        y.clamp(min_y, max_y).round() as i32,
    ))
}

fn committed(old: &Client, new: &Client, size: [f64; 2]) -> bool {
    old.address == new.address
        && old.pid == new.pid
        && old.monitor == new.monitor
        && old.workspace.id == new.workspace.id
        && new.size == size
        && (old.rect().center().0 - new.rect().center().0).abs()
            <= (old.size[0] - size[0]).abs() / 2. + 2.
        && (old.rect().center().1 - new.rect().center().1).abs()
            <= (old.size[1] - size[1]).abs() / 2. + 2.
}

#[cfg(feature = "desktop")]
mod runtime {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    static GENERATION: AtomicU64 = AtomicU64::new(0);
    pub(crate) fn cancel_anchor() {
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
    pub(crate) fn plan_anchor(size: [f64; 2], reset: bool) -> Option<impl FnOnce() + Send> {
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        if !super::super::opted_in() {
            return None;
        }
        let h = super::super::hypr().ok()?;
        if !h.lua() {
            return None;
        }
        let pid = std::process::id();
        let old = widget(&h.clients().ok()?, pid)?.clone();
        let monitors = h.monitors().ok()?;
        let monitor = monitors
            .iter()
            .find(|m| reset && m.focused)
            .or_else(|| monitors.iter().find(|m| m.id == old.monitor))?;
        let (x, y) = position(&old, monitor, size, reset)?;
        Some(move || {
            let end = Instant::now() + Duration::from_millis(280);
            let current =
                || GENERATION.load(Ordering::SeqCst) == generation && Instant::now() < end;
            while current() {
                let Ok(clients) = h.clients() else { return };
                let Some(new) = widget(&clients, pid) else {
                    return;
                };
                if new.address != old.address {
                    return;
                }
                if new.size == size {
                    if committed(&old, new, size) && current() && new.at != [x as f64, y as f64] {
                        let _ = h.move_widget(old.id(), pid, x, y);
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
        })
    }
}
#[cfg(feature = "desktop")]
pub(crate) use runtime::{cancel_anchor, plan_anchor};

#[cfg(test)]
mod tests {
    use super::*;
    fn own() -> Client {
        Client {
            pid: 100,
            address: "0xabc".into(),
            title: "Sparky widget".into(),
            mapped: true,
            floating: true,
            at: [400., 60.],
            size: [400., 52.],
            ..Default::default()
        }
    }
    #[test]
    fn position_keeps_the_top_center_and_clamps_to_the_work_area() {
        let m = Monitor {
            width: 2400.,
            height: 1600.,
            scale: 2.,
            reserved: [0., 32., 0., 12.],
            ..Default::default()
        };
        assert_eq!(position(&own(), &m, [472., 368.], false), Some((364, 60)));
        assert_eq!(position(&own(), &m, [472., 368.], true), Some((364, 50)));
        let near_edge = Client {
            at: [0., 720.],
            ..own()
        };
        assert_eq!(
            position(&near_edge, &m, [472., 368.], false),
            Some((8, 412))
        );
        assert_eq!(position(&own(), &m, [1300., 368.], true), None);
    }
    #[test]
    fn stale_or_ambiguous_widget_never_receives_a_delayed_move() {
        let size = [472., 368.];
        let mut new = Client {
            size,
            at: [364., 60.],
            ..own()
        };
        assert!(committed(&own(), &new, size));
        assert!(!committed(&own(), &own(), size));
        assert!(widget(&[own(), new.clone()], 100).is_none());
        assert!(widget(&[own()], 123).is_none());
        new.address = "0x123".into();
        assert!(!committed(&own(), &new, size));
        new.address = own().address;
        new.at = [700., 350.];
        assert!(!committed(&own(), &new, size));
    }
}
