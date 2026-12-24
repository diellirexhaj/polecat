//! Pictures of the window without anybody clicking: for the documentation and for tests.
//!
//! `polecat --shot out.png --do "tune; step design; wait 1" --size 1440x900`

use crate::app::{App, commands};
use crate::state::{Arrange, Chart, Step, Tab};
use egui::{ColorImage, Context, ViewportCommand};
use std::sync::{Arc, Mutex};

pub struct Shot {
    pub file: String,
    /// Another file for a picture in the middle of the script.
    between: Option<String>,
    pub todo: Vec<String>,
    wait: f64,
    at: usize,
    asked: bool,
    frames: usize,
    picture: Arc<Mutex<Option<Arc<ColorImage>>>>,
}

impl Shot {
    pub fn new(file: &str, script: &str) -> Shot {
        Shot { file: file.into(), between: None, todo: script.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(), wait: 0.0, at: 0, asked: false, frames: 0, picture: Default::default() }
    }

    /// Returns true when the picture is saved.
    pub fn step(&mut self, ctx: &Context, app: &mut App) -> bool {
        ctx.request_repaint();
        self.frames += 1;
        let now = ctx.input(|i| i.time);
        let shot = self.picture.lock().ok().and_then(|mut p| p.take());
        if let Some(image) = shot {
            let between = self.between.take();
            let file = between.as_ref().unwrap_or(&self.file);
            if let Err(e) = write(file, &image) {
                eprintln!("{file}: {e}");
            }
            self.asked = false;
            if between.is_none() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return true;
            }
            return false;
        }
        let s = &app.s;
        if self.asked || self.frames < 4 || now < self.wait || s.tuning.busy() || s.fitting.busy() || s.rules_busy() || s.crowd_busy() {
            return false;
        }
        if let Some(t) = self.todo.get(self.at).cloned() {
            self.at += 1;
            self.frames = 0;
            if let Err(e) = self.run(ctx, app, &t, now) {
                eprintln!("{t}: {e}");
            }
            return false;
        }
        self.ask(ctx);
        false
    }

    fn ask(&mut self, ctx: &Context) {
        self.asked = true;
        let (to, c) = (self.picture.clone(), ctx.clone());
        ctx.request_screenshot(move |image| {
            if let Ok(mut p) = to.lock() {
                *p = Some(image);
            }
            c.request_repaint();
        });
    }

    fn run(&mut self, ctx: &Context, app: &mut App, t: &str, now: f64) -> Result<(), String> {
        let (word, rest) = t.split_once(' ').unwrap_or((t, ""));
        let rest = rest.trim();
        let number = || rest.parse::<f64>().map_err(|e| e.to_string());
        let s = &mut app.s;
        match word {
            "wait" => self.wait = now + number()?,
            "picture" => {
                self.between = Some(rest.into());
                self.ask(ctx);
            }
            "machine" => {
                if polecat_core::plants::find(rest).is_none() {
                    return Err("no such machine".into());
                }
                crate::panels::pick_machine(ctx, s, rest);
            }
            "step" => s.set.step = Step::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(rest)).ok_or("no such step")?,
            "tab" => s.set.tab = Tab::ALL.into_iter().find(|x| x.name().eq_ignore_ascii_case(rest)).ok_or("no such table")?,
            "charts" => {
                let list: Vec<Chart> = rest.split(',').filter_map(|n| Chart::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(n.trim()))).collect();
                let g = s.grid();
                for (i, c) in list.iter().enumerate().take(6) {
                    g.charts[i] = *c;
                }
                g.arrange = match list.len() {
                    0 | 1 => Arrange::One,
                    2 => Arrange::Two,
                    3 => Arrange::Three,
                    4 => Arrange::Four,
                    _ => Arrange::Six,
                };
            }
            "time" => {
                s.play = false;
                s.play_at = number()?;
            }
            "report" => std::fs::write(rest, crate::report::html(s)).map_err(|e| e.to_string())?,
            "block" => {
                let b = polecat_core::controller::Block { on: true, kind: polecat_core::controller::Kind::Lead { w: number()?, deg: 35.0 } };
                s.project.controller.blocks.push(b);
            }
            "lqg" => {
                let v: Vec<f64> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
                let [control, estimate, integral] = v[..] else { return Err("three numbers, please".into()) };
                let x = polecat_core::tune::lqg(&s.a.plant, &polecat_core::tune::Lqg { control, estimate, integral })?;
                let c = &mut s.project.controller;
                c.pid_on = false;
                c.gain = 1.0;
                c.blocks = vec![polecat_core::controller::Block { on: true, kind: x.block }];
            }
            "forward" => s.project.controller.feedforward.velocity = number()?,
            "kp" => s.project.controller.pid.kp = number()?,
            "import" => {
                let r = s.import.take().ok_or("nothing to import")?.record()?;
                crate::panels::take_recording(ctx, s, r);
            }
            "open" => crate::files::open_path(ctx, s, rest),
            "lesson" => crate::side::start(ctx, s, number()? as usize),
            "connect" => crate::board::connect_simulated(s),
            "test" => crate::board::start_test(s),
            "loop" => crate::board::run_loop(s),
            "use" => crate::board::use_fit(ctx, s, 0),
            "keep" => {
                s.keep(None);
            }
            "origin" => s.origin = if rest == "formula" { crate::state::Origin::Formula } else if rest == "measured" { crate::state::Origin::Measured } else { crate::state::Origin::Library },
            "do" => {
                let c = commands(s).into_iter().find(|c| c.name.eq_ignore_ascii_case(rest)).ok_or("no such command")?;
                (c.run)(app, ctx);
            }
            _ => return Err("not understood".into()),
        }
        Ok(())
    }
}

pub fn write(path: &str, image: &egui::ColorImage) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), image.width() as u32, image.height() as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    e.write_header().and_then(|mut w| w.write_image_data(&bytes)).map_err(|e| e.to_string())
}
