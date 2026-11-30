//! The same ARGB surface backs the Wayland panel and the headless screenshot tests.
use crate::metrics::{Meter, Metrics};
use cairo::{Context, FontSlant, FontWeight, Format, ImageSurface, LineCap, LineJoin};
use std::error::Error;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const WIDTH: u32 = 420;
const HEIGHT: u32 = 264;
const EDGE: f64 = 23.0;
const WHITE: u32 = 0xf3f4f6;
const DIM: u32 = 0xa6abb5;
const GREEN: u32 = 0x78dcab;
const BLUE: u32 = 0x71c9f5;
const PURPLE: u32 = 0xb899ed;
const RED: u32 = 0xef6265;
const MUTED_DOT: u32 = 0x69676a;
type DrawResult<T = ()> = Result<T, cairo::Error>;

/// Keep all allocated workspaces, including a visible empty one, without covering the clock.
fn workspace_tiles(
    workspaces: &[(u32, bool)],
) -> impl Iterator<Item = (u32, bool, f64, u32, f64)> + '_ {
    let mut x = EDGE;
    let mut row = 0;
    workspaces.iter().map(move |&(number, visible)| {
        let digits = number.checked_ilog10().unwrap_or(0) + 1;
        // At 19px the DejaVu Sans digits each occupy about 12px.
        let width = (f64::from(digits) * 12.0 + 12.0).max(32.0);
        if x + width > f64::from(WIDTH) - 115.0 {
            row += 1;
            x = EDGE;
        }
        let tile = (number, visible, x, row, width);
        x += width + 6.0;
        tile
    })
}

pub fn size(workspaces: &[(u32, bool)]) -> (u32, u32) {
    let extra_rows = workspace_tiles(workspaces).last().map_or(0, |t| t.3);
    (WIDTH, HEIGHT + 36 * extra_rows)
}

fn color(ctx: &Context, rgb: u32) {
    let channel = |shift: u32| f64::from((rgb >> shift) & 255) / 255.0;
    ctx.set_source_rgb(channel(16), channel(8), channel(0));
}

fn rounded(ctx: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w / 2.0).min(h / 2.0);
    ctx.new_sub_path();
    ctx.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    ctx.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    ctx.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    ctx.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    ctx.close_path();
}

fn line(ctx: &Context, points: &[(f64, f64)]) -> DrawResult {
    let (start, rest) = points.split_first().unwrap();
    ctx.move_to(start.0, start.1);
    for &(x, y) in rest {
        ctx.line_to(x, y);
    }
    ctx.stroke()
}

#[derive(Clone, Copy)]
enum Icon {
    Disk,
    Memory,
    Load,
    Ethernet,
    Wifi,
    Tailscale { connected: bool },
    Speaker(bool),
}

fn icon(ctx: &Context, kind: Icon, x: f64, center_y: f64, tint: u32) -> DrawResult {
    ctx.save()?;
    ctx.translate(x, center_y - 9.0);
    ctx.scale(0.78, 0.78);
    color(ctx, tint);
    ctx.set_line_width(1.65);
    ctx.set_line_cap(LineCap::Round);
    ctx.set_line_join(LineJoin::Round);
    match kind {
        Icon::Disk => {
            rounded(ctx, 1.5, 12.0, 21.0, 8.0, 1.8);
            ctx.stroke()?;
            line(ctx, &[(1.8, 12.5), (6.0, 4.0), (18.2, 4.0), (22.2, 12.5)])?;
            for x in [5.5, 9.5] {
                ctx.arc(x, 16.0, 0.8, 0.0, TAU);
                ctx.fill()?;
            }
        }
        Icon::Memory => {
            rounded(ctx, 2.0, 5.5, 20.0, 13.0, 1.3);
            ctx.stroke()?;
            for x in [6.0, 10.0, 14.0, 18.0] {
                line(ctx, &[(x, 8.3), (x, 12.0)])?;
                line(ctx, &[(x, 16.0), (x, 18.2)])?;
            }
            line(ctx, &[(1.0, 14.5), (23.0, 14.5)])?;
        }
        Icon::Load => {
            rounded(ctx, 2.0, 4.0, 20.0, 16.0, 2.0);
            ctx.stroke()?;
            line(
                ctx,
                &[
                    (4.0, 14.5),
                    (8.0, 11.0),
                    (12.0, 14.0),
                    (16.5, 8.0),
                    (20.0, 11.5),
                ],
            )?;
        }
        Icon::Ethernet => {
            line(
                ctx,
                &[
                    (2.0, 5.0),
                    (22.0, 5.0),
                    (22.0, 17.0),
                    (16.0, 17.0),
                    (13.0, 20.0),
                    (8.0, 17.0),
                    (2.0, 17.0),
                    (2.0, 5.0),
                ],
            )?;
            for x in [6.5, 10.0, 13.5, 17.0] {
                line(ctx, &[(x, 7.0), (x, 10.0)])?;
            }
        }
        Icon::Wifi => {
            ctx.set_line_width(2.7);
            for r in [16.0, 10.5, 5.0] {
                ctx.arc(12.0, 20.0, r, -2.32, -0.82);
                ctx.stroke()?;
            }
            ctx.arc(12.0, 19.8, 1.6, 0.0, TAU);
            ctx.fill()?;
        }
        Icon::Tailscale { connected } => {
            for row in 0..3 {
                for col in 0..3 {
                    let active = row == 1 || (row == 2 && col == 1);
                    color(ctx, if active { WHITE } else { MUTED_DOT });
                    let cx = 3.5 + f64::from(col) * 8.5;
                    let cy = 3.5 + f64::from(row) * 8.5;
                    ctx.arc(cx, cy, 2.85, 0.0, TAU);
                    ctx.fill()?;
                }
            }
            if !connected {
                color(ctx, RED);
                ctx.set_line_width(3.0);
                line(ctx, &[(0.0, 24.0), (24.0, 0.0)])?;
            }
        }
        Icon::Speaker(muted) => {
            line(
                ctx,
                &[
                    (2.0, 9.0),
                    (6.0, 9.0),
                    (12.5, 4.0),
                    (12.5, 20.0),
                    (6.0, 15.0),
                    (2.0, 15.0),
                    (2.0, 9.0),
                ],
            )?;
            if muted {
                line(ctx, &[(16.0, 9.0), (22.0, 15.0)])?;
                line(ctx, &[(22.0, 9.0), (16.0, 15.0)])?;
            } else {
                for r in [6.0, 10.0] {
                    ctx.arc(11.0, 12.0, r, -0.68, 0.68);
                    ctx.stroke()?;
                }
            }
        }
    }
    ctx.restore()
}

enum Align {
    Left,
    Center,
    Right,
}

struct Label {
    x: f64,
    width: f64,
    align: Align,
}

impl Label {
    fn draw(&self, ctx: &Context, value: &str, y: f64, font_size: f64, rgb: u32) -> DrawResult {
        let mut text: String = value.chars().filter(|c| !c.is_control()).collect();
        ctx.set_font_size(font_size);
        let mut width = ctx.text_extents(&text)?.x_advance();
        if width > self.width {
            loop {
                text.pop();
                text.push('…');
                width = ctx.text_extents(&text)?.x_advance();
                if width <= self.width || text == "…" {
                    break;
                }
                text.pop();
            }
        }
        color(ctx, rgb);
        let x = match self.align {
            Align::Left => self.x,
            Align::Center => self.x + (self.width - width) / 2.0,
            Align::Right => self.x + self.width - width,
        };
        let ext = ctx.font_extents()?;
        ctx.move_to(x, y + (ext.ascent() - ext.descent()) / 2.0);
        ctx.show_text(&text)
    }
}

fn left(x: f64, width: f64) -> Label {
    Label {
        x,
        width,
        align: Align::Left,
    }
}

fn meter(
    ctx: &Context,
    y: f64,
    name: &str,
    value: Option<&Meter>,
    mark: Icon,
    tint: u32,
) -> DrawResult {
    icon(ctx, mark, EDGE, y, WHITE)?;
    left(53.0, 50.0).draw(ctx, name, y, 16.0, WHITE)?;
    left(112.0, 132.0).draw(ctx, value.map_or("—", |m| &m.text), y, 16.0, WHITE)?;
    const WIDTH: f64 = 146.0;
    color(ctx, 0x3d424c);
    rounded(ctx, 251.0, y - 5.5, WIDTH, 11.0, 5.5);
    ctx.fill()?;
    if let Some(m) = value.filter(|m| m.fraction.is_finite() && m.fraction > 0.0) {
        color(ctx, tint);
        rounded(ctx, 251.0, y - 5.5, WIDTH * m.fraction.min(1.0), 11.0, 5.5);
        ctx.fill()?;
    }
    Ok(())
}

fn footer(ctx: &Context, m: &Metrics) -> DrawResult {
    let net = m.network.as_ref();
    let wifi = net.is_some_and(|n| n.wifi);
    if net.is_some() {
        icon(
            ctx,
            if wifi { Icon::Wifi } else { Icon::Ethernet },
            EDGE,
            207.0,
            WHITE,
        )?;
    }
    let speed = net.and_then(|n| n.speed.as_deref()).unwrap_or("—");
    left(53.0, 104.0).draw(ctx, speed, if wifi { 201.5 } else { 207.0 }, 16.0, WHITE)?;
    if wifi {
        let ssid = net.and_then(|n| n.ssid.as_deref()).unwrap_or("—");
        left(53.0, 106.0).draw(ctx, ssid, 219.0, 13.0, DIM)?;
    }
    color(ctx, 0x3d4149);
    ctx.set_line_width(1.0);
    for x in [165.0, 300.0] {
        line(ctx, &[(x, 193.0), (x, 220.0)])?;
    }
    if let Some(connected) = m.tailscale {
        icon(ctx, Icon::Tailscale { connected }, 184.0, 207.0, WHITE)?;
    } else {
        left(184.0, 20.0).draw(ctx, "—", 207.0, 16.0, DIM)?;
    }
    left(212.0, 81.0).draw(
        ctx,
        m.hostname.as_deref().unwrap_or("—"),
        207.0,
        16.0,
        WHITE,
    )?;
    icon(
        ctx,
        Icon::Speaker(m.volume.as_ref().is_some_and(|v| v.muted)),
        314.0,
        207.0,
        WHITE,
    )?;
    let volume = m.volume.as_ref().map(|v| {
        if v.muted {
            "Mute".into()
        } else {
            format!("{}%", v.percent)
        }
    });
    Label {
        x: 339.0,
        width: 58.0,
        align: Align::Right,
    }
    .draw(ctx, volume.as_deref().unwrap_or("—"), 207.0, 16.0, WHITE)
}

fn surface(
    workspaces: &[(u32, bool)],
    m: &Metrics,
    time: &str,
    date: &str,
    scale: u32,
) -> DrawResult<ImageSurface> {
    let (w, h) = size(workspaces);
    let scaled = |v: u32| {
        v.checked_mul(scale)
            .and_then(|n| i32::try_from(n).ok())
            .filter(|v| *v > 0)
            .ok_or(cairo::Error::InvalidSize)
    };
    let image = ImageSurface::create(Format::ARgb32, scaled(w)?, scaled(h)?)?;
    let ctx = Context::new(&image)?;
    ctx.scale(f64::from(scale), f64::from(scale));
    rounded(&ctx, 0.6, 0.6, f64::from(w) - 1.2, f64::from(h) - 1.2, 17.0);
    ctx.set_source_rgba(0.046, 0.057, 0.073, 0.975);
    ctx.fill_preserve()?;
    color(&ctx, 0x3a4049);
    ctx.set_line_width(1.0);
    ctx.stroke()?;
    ctx.select_font_face("DejaVu Sans", FontSlant::Normal, FontWeight::Bold);
    Label {
        x: 306.0,
        width: 91.0,
        align: Align::Right,
    }
    .draw(&ctx, time, 33.0, 20.0, WHITE)?;
    ctx.select_font_face("DejaVu Sans", FontSlant::Normal, FontWeight::Normal);
    for (number, visible, x, row, width) in workspace_tiles(workspaces) {
        let y = 33.0 + f64::from(row) * 36.0;
        if visible {
            color(&ctx, 0xf0f0f2);
            rounded(&ctx, x, y - 17.0, width, 34.0, 6.5);
            ctx.fill()?;
        }
        Label {
            x,
            width,
            align: Align::Center,
        }
        .draw(
            &ctx,
            &number.to_string(),
            y,
            19.0,
            if visible { 0x15171b } else { WHITE },
        )?;
    }
    ctx.translate(0.0, f64::from(h - HEIGHT));
    color(&ctx, 0x434851);
    line(&ctx, &[(EDGE, 62.0), (397.0, 62.0)])?;
    meter(&ctx, 92.0, "Disk", m.disk.as_ref(), Icon::Disk, GREEN)?;
    meter(&ctx, 126.0, "Mem", m.memory.as_ref(), Icon::Memory, BLUE)?;
    meter(&ctx, 160.0, "Load", m.load.as_ref(), Icon::Load, PURPLE)?;
    footer(&ctx, m)?;
    Label {
        x: EDGE,
        width: 374.0,
        align: Align::Right,
    }
    .draw(&ctx, date, 240.0, 15.0, DIM)?;
    Ok(image)
}

pub fn pixels(
    workspaces: &[(u32, bool)],
    metrics: &Metrics,
    time: &str,
    date: &str,
    scale: u32,
) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(surface(workspaces, metrics, time, date, scale)?
        .take_data()?
        .to_vec())
}

#[cfg(test)]
#[path = "../tests/render/cases.rs"]
mod cases;
