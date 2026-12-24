//! What the app knows: the project with its history, the settings, and the results on screen.

use crate::board::Board;
use crate::panels::Import;
use crate::plot::View;
use crate::side::Side;
use crate::theme::{self, Look};
use crate::work::{Analysis, Job, Key, Outcome, RuleRow, rule_rows};
use serde::{Deserialize, Serialize};
use polecat_core::advice::Fix;
use polecat_core::codegen::{self, Language, Subject};
use polecat_core::controller::{Controller, Pid};
use polecat_core::ident::{Fit, Measured, Record};
use polecat_core::project::{self, Crowd, Kept, Project, Source};
use polecat_core::tune::{Form, Wish};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    #[default]
    Machine,
    Design,
    Reality,
    Board,
    Code,
}

impl Step {
    pub const ALL: [Step; 5] = [Step::Machine, Step::Design, Step::Reality, Step::Board, Step::Code];

    pub fn name(self) -> &'static str {
        match self {
            Step::Machine => "Machine",
            Step::Design => "Design",
            Step::Reality => "Reality",
            Step::Board => "Board",
            Step::Code => "Code",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Step::Machine => "What do you want to control? Pick a machine, type its formula, or load a measurement.",
            Step::Design => "Tune the controller by hand or let Polecat do it. Pull on the charts to change it.",
            Step::Reality => "Test the design with sampling, limits, noise and play, before anything can break.",
            Step::Board => "Measure the real machine and run the controller on it, over USB. A simulated board is built in.",
            Step::Code => "The finished controller as source code for your chip, PLC or computer.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Chart {
    Output,
    Actuator,
    Machine,
    Alone,
    Locus,
    Magnitude,
    Phase,
    Nyquist,
    Nichols,
    Sensitivity,
    Measurement,
    Live,
    Code,
}

impl Chart {
    pub const ALL: [Chart; 13] = [
        Chart::Output,
        Chart::Actuator,
        Chart::Machine,
        Chart::Alone,
        Chart::Locus,
        Chart::Magnitude,
        Chart::Phase,
        Chart::Nyquist,
        Chart::Nichols,
        Chart::Sensitivity,
        Chart::Measurement,
        Chart::Live,
        Chart::Code,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Chart::Output => "Output",
            Chart::Actuator => "Actuator",
            Chart::Machine => "Machine view",
            Chart::Alone => "Machine alone",
            Chart::Locus => "Root locus",
            Chart::Magnitude => "Bode magnitude",
            Chart::Phase => "Bode phase",
            Chart::Nyquist => "Nyquist",
            Chart::Nichols => "Nichols",
            Chart::Sensitivity => "Sensitivity",
            Chart::Measurement => "Measurement",
            Chart::Live => "Live",
            Chart::Code => "Code",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Chart::Output => "What the machine does: the wanted value, the calculated answer and the answer on a real chip.",
            Chart::Actuator => "What the controller asks of the motor, valve or heater. It should stay inside its limits.",
            Chart::Machine => "The machine moves the way the simulation says. Press play, or move the pointer over the output chart.",
            Chart::Alone => "How the machine answers a step of its input when nobody controls it.",
            Chart::Locus => "Where the poles of the loop go when the gain changes. Left is calm, right of the middle is unstable. Pull a square to move a pole.",
            Chart::Magnitude => "Gain of the loop over frequency. Pull the line up or down to change the gain, pull a diamond to move a filter.",
            Chart::Phase => "Phase of the loop. The distance to −180° where the gain is 0 dB is the phase margin.",
            Chart::Nyquist => "The loop as one curve. The further it stays away from the point −1, the more change it survives.",
            Chart::Nichols => "Gain over phase, with lines of the closed loop. The cross at −180° and 0 dB is the point to avoid.",
            Chart::Sensitivity => "How much the loop suppresses disturbances (S) and follows the reference (T). A high peak means fragile.",
            Chart::Measurement => "A recording of the real machine with the fitted model on top.",
            Chart::Live => "What the board sends right now.",
            Chart::Code => "The source code that belongs to this design.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arrange {
    One,
    Two,
    Stack,
    Three,
    Four,
    Six,
}

impl Arrange {
    pub const ALL: [Arrange; 6] = [Arrange::One, Arrange::Two, Arrange::Stack, Arrange::Three, Arrange::Four, Arrange::Six];

    pub fn cells(self) -> usize {
        match self {
            Arrange::One => 1,
            Arrange::Two | Arrange::Stack => 2,
            Arrange::Three => 3,
            Arrange::Four => 4,
            Arrange::Six => 6,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Arrange::One => "One chart",
            Arrange::Two => "Two side by side",
            Arrange::Stack => "Two stacked",
            Arrange::Three => "One large, two small",
            Arrange::Four => "Four charts",
            Arrange::Six => "Six charts",
        }
    }
}

/// The charts of one step and how the space is shared.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub arrange: Arrange,
    pub charts: [Chart; 6],
    pub split: [f32; 2],
    #[serde(skip)]
    pub views: [View; 6],
    #[serde(skip)]
    pub big: Option<usize>,
}

impl Grid {
    fn new(arrange: Arrange, charts: [Chart; 6], split: [f32; 2]) -> Grid {
        Grid { arrange, charts, split, views: Default::default(), big: None }
    }

    pub fn for_step(s: Step) -> Grid {
        use Chart::*;
        match s {
            Step::Machine => Grid::new(Arrange::Four, [Machine, Alone, Locus, Magnitude, Nyquist, Phase], [0.52, 0.5]),
            Step::Design => Grid::new(Arrange::Four, [Output, Locus, Actuator, Magnitude, Nyquist, Phase], [0.5, 0.5]),
            Step::Reality => Grid::new(Arrange::Four, [Output, Machine, Actuator, Nyquist, Sensitivity, Phase], [0.58, 0.56]),
            Step::Board => Grid::new(Arrange::Two, [Live, Measurement, Output, Magnitude, Actuator, Phase], [0.52, 0.5]),
            Step::Code => Grid::new(Arrange::Two, [Code, Output, Actuator, Magnitude, Phase, Nyquist], [0.6, 0.5]),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Rules,
    Kept,
    Numbers,
    Records,
    Crowd,
    History,
    Log,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Rules, Tab::Kept, Tab::Numbers, Tab::Crowd, Tab::Records, Tab::History, Tab::Log];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Rules => "Tuning rules",
            Tab::Kept => "Designs",
            Tab::Numbers => "Numbers",
            Tab::Records => "Measurements",
            Tab::Crowd => "Robustness",
            Tab::History => "History",
            Tab::Log => "Log",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Tab::Rules => "The famous tuning rules side by side, tried on your machine. Click one to use it.",
            Tab::Kept => "Designs you kept, to compare them in all charts.",
            Tab::Numbers => "Everything the charts show, as numbers: calculated next to simulated.",
            Tab::Records => "Recordings of the real machine and the models that fit them.",
            Tab::Crowd => "The same controller on many machines that are all a little different.",
            Tab::History => "Every change so far. Click a line to go back to it.",
            Tab::Log => "What happened, and what the board said.",
        }
    }
}

/// Everything that is remembered between two starts, except for the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub look: Look,
    pub size: f32,
    pub step: Step,
    pub grids: [Grid; 5],
    pub left: bool,
    pub right: bool,
    pub bottom: bool,
    pub path: bool,
    pub tab: Tab,
    pub wish: Wish,
    pub rule_form: Form,
    pub language: Language,
    pub show_ideal: bool,
    pub show_real: bool,
    pub show_plant: bool,
    pub show_marks: bool,
    pub hertz: bool,
    pub percent: f64,
    pub runs: usize,
    pub crowd: bool,
    pub recent: Vec<String>,
    pub welcome: bool,
    pub lessons: Vec<String>,
    pub baud: u32,
    pub standard_form: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            look: Look::Dark,
            size: 1.0,
            step: Step::Machine,
            grids: Step::ALL.map(Grid::for_step),
            left: true,
            right: true,
            bottom: true,
            path: true,
            tab: Tab::Rules,
            wish: Wish::default(),
            rule_form: Form::Pid,
            language: Language::Arduino,
            show_ideal: true,
            show_real: true,
            show_plant: true,
            show_marks: true,
            hertz: false,
            percent: 20.0,
            runs: 40,
            crowd: false,
            recent: vec![],
            welcome: true,
            lessons: vec![],
            baud: 115_200,
            standard_form: false,
        }
    }
}

/// Place of the pointer that all charts share.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cursor {
    pub time: Option<f64>,
    pub w: Option<f64>,
}

pub struct Entry {
    pub what: String,
    pub project: Project,
    /// File of the other project, when this step has opened a different one.
    place: Option<Place>,
}

/// Where a project lives.
#[derive(Clone, Default)]
pub struct Place {
    pub file: Option<String>,
    /// What is on the disk.
    pub saved: Option<Project>,
    /// Never saved since the program started with it.
    pub loose: bool,
}

/// Tells recordings apart, also when two of them share a name.
pub fn mark_of(r: &Record) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    (&r.name, r.len(), r.dt.to_bits(), r.r.len()).hash(&mut h);
    for v in [&r.u, &r.y] {
        v.iter().step_by((v.len() / 64).max(1)).for_each(|x| x.to_bits().hash(&mut h));
    }
    h.finish()
}

pub struct Line {
    pub good: bool,
    pub text: String,
}

pub struct State {
    pub project: Project,
    /// The project as it was at the last step of the history.
    settled: Project,
    pub undo: Vec<Entry>,
    pub redo: Vec<Entry>,
    pub place: Place,
    pub set: Settings,
    pub a: Analysis,
    /// Why the present project cannot be calculated. Then `a` is still the last good one.
    pub trouble: Option<String>,
    pub kept: Vec<(Key, Outcome)>,
    /// Results of the kept designs that no chart shows.
    hidden: Vec<(Key, Outcome)>,
    /// A design the pointer rests on in a table.
    pub ghost: Option<Outcome>,
    pub ghost_next: Option<Outcome>,
    pub cursor: Cursor,
    pub cursor_next: Cursor,
    pub formula: String,
    pub formula_trouble: Option<String>,
    pub record: Option<String>,
    /// Models of the recordings, found by [`mark_of`].
    fits: Vec<(u64, Vec<Fit>)>,
    pub rules: Vec<RuleRow>,
    rules_key: Option<(Key, Form)>,
    pub crowd: Option<Crowd>,
    crowd_key: Option<(Key, u64, usize)>,
    pub tuning: Job<(Result<Pid, String>, Wish, Stamp)>,
    /// Somebody asked for another tuning while one was running.
    tune_again: bool,
    /// Goes up whenever another project or machine takes the place of the present one.
    generation: u64,
    ruling: Job<((Key, Form), Vec<RuleRow>)>,
    crowding: Job<((Key, u64, usize), Result<Crowd, String>)>,
    pub fitting: Job<(u64, Vec<Fit>)>,
    /// Recordings whose models are looked for next.
    to_fit: VecDeque<Arc<Record>>,
    pub log: VecDeque<Line>,
    pub toast: Option<(String, f64)>,
    pub play: bool,
    pub play_at: f64,
    pub board: Board,
    pub origin: Origin,
    pub import: Option<Import>,
    pub fit_shown: usize,
    pub block_text: String,
    /// The formula has changed: tune again as soon as nobody types any more.
    pub tune_soon: bool,
    /// The tuning at the start, which nobody asked for, only goes into the log.
    pub first_tune: bool,
    pub side: Side,
    /// Running lesson, and how many of its tasks are done.
    pub lesson: Option<(String, usize)>,
    pub word: String,
    spectrum: Option<(u64, Vec<Measured>)>,
    model: Option<(u64, String, Vec<f64>)>,
}

/// What a tuning was started for. Its result only counts while this is still on the screen.
#[derive(Clone, PartialEq)]
pub struct Stamp {
    generation: u64,
    source: Source,
    controller: Controller,
}

/// Where the machine comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Library,
    Formula,
    Measured,
}

impl Origin {
    pub fn of(p: &Project) -> Origin {
        match p.source {
            Source::Library { .. } => Origin::Library,
            Source::Formula { .. } => Origin::Formula,
            Source::Measured { .. } => Origin::Measured,
        }
    }
}

impl State {
    pub fn new(project: Project, set: Settings) -> State {
        let (project, a) = match Analysis::new(&project) {
            Ok(a) => (project, a),
            Err(_) => {
                let p = Project::default();
                let a = Analysis::new(&p).expect("the built-in machine works");
                (p, a)
            }
        };
        let formula = formula_of(&project);
        State {
            settled: project.clone(),
            record: project.records.first().map(|r| r.name.clone()),
            project,
            place: Place::default(),
            undo: vec![],
            redo: vec![],
            set,
            a,
            trouble: None,
            kept: vec![],
            hidden: vec![],
            ghost: None,
            ghost_next: None,
            cursor: Cursor::default(),
            cursor_next: Cursor::default(),
            formula,
            formula_trouble: None,
            fits: vec![],
            rules: vec![],
            rules_key: None,
            crowd: None,
            crowd_key: None,
            tuning: Job::default(),
            tune_again: false,
            generation: 0,
            ruling: Job::default(),
            crowding: Job::default(),
            fitting: Job::default(),
            to_fit: VecDeque::new(),
            log: VecDeque::new(),
            toast: None,
            play: true,
            play_at: 0.0,
            board: Board::default(),
            origin: Origin::Library,
            import: None,
            fit_shown: 0,
            block_text: String::new(),
            tune_soon: false,
            first_tune: false,
            side: Side::default(),
            lesson: None,
            word: String::new(),
            spectrum: None,
            model: None,
        }
    }

    pub fn mark_saved(&mut self, file: Option<String>) {
        self.settle(false);
        self.place = Place { file, saved: Some(self.project.clone()), loose: false };
    }

    /// Frequency response straight from the chosen recording.
    pub fn chosen_spectrum(&self) -> Option<&[Measured]> {
        let mark = mark_of(self.chosen_record()?);
        self.spectrum.as_ref().filter(|s| s.0 == mark).map(|s| s.1.as_slice()).filter(|v| !v.is_empty())
    }

    /// Name and curve of the model that is shown over the chosen recording.
    pub fn model_line(&self) -> Option<(String, Vec<f64>)> {
        let mark = mark_of(self.chosen_record()?);
        self.model.as_ref().filter(|m| m.0 == mark).map(|m| (m.1.clone(), m.2.clone()))
    }

    fn look_at_record(&mut self) {
        let Some(r) = self.chosen_record().cloned() else {
            self.spectrum = None;
            self.model = None;
            return;
        };
        let name = mark_of(&r);
        if self.spectrum.as_ref().is_none_or(|s| s.0 != name) {
            // In a closed loop the controller answers the noise too, so input over output would mislead.
            let v = if r.r.is_empty() { polecat_core::ident::spectrum(&r) } else { vec![] };
            self.spectrum = Some((name, v));
        }
        let shown = self.chosen_fits().and_then(|f| f.get(self.fit_shown.min(f.len().saturating_sub(1)))).cloned();
        let title = shown.as_ref().map(|f| format!("{}, {} %", f.model.name(), polecat_core::tf::tidy_digits(f.percent, 3)));
        if title.as_ref() != self.model.as_ref().filter(|m| m.0 == name).map(|m| &m.1) {
            self.model = match (shown, title) {
                (Some(f), Some(t)) => Some((name, t, polecat_core::ident::replay(&f, &r))),
                _ => None,
            };
        }
    }

    pub fn grid(&mut self) -> &mut Grid {
        &mut self.set.grids[self.set.step as usize]
    }

    /// Puts a chart on the screen, in the last place of the present step if it is not there yet.
    pub fn show_chart(&mut self, c: Chart) {
        let g = self.grid();
        let n = g.arrange.cells();
        g.big = None;
        if !g.charts[..n].contains(&c) {
            g.charts[n - 1] = c;
            g.views[n - 1] = View::default();
        }
    }

    pub fn say(&mut self, good: bool, text: impl Into<String>) {
        let text = text.into();
        self.log.push_back(Line { good, text });
        while self.log.len() > 500 {
            self.log.pop_front();
        }
    }

    /// A message that everybody sees for a moment.
    pub fn tell(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let text = text.into();
        self.toast = Some((text.clone(), ctx.input(|i| i.time) + 4.0));
        self.say(true, text);
    }

    pub fn changed_since_save(&self) -> bool {
        match &self.place.saved {
            Some(s) => *s != self.settled,
            None => self.place.loose || !self.undo.is_empty(),
        }
    }

    /// Replaces everything, as after opening a file.
    pub fn open(&mut self, p: Project, file: Option<String>, what: &str) {
        self.settle(false);
        let before = std::mem::replace(&mut self.project, p);
        let saved = file.is_some().then(|| self.project.clone());
        let place = std::mem::replace(&mut self.place, Place { file, saved, loose: false });
        self.undo.push(Entry { what: what.into(), project: before, place: Some(place) });
        self.redo.clear();
        self.settled = self.project.clone();
        self.fresh();
    }

    /// After another machine: old zooms and results mean nothing any more.
    fn fresh(&mut self) {
        self.generation += 1;
        self.tune_soon = false;
        self.tune_again = false;
        self.rules.clear();
        self.rules_key = None;
        self.fit_shown = 0;
        for g in &mut self.set.grids {
            g.views = Default::default();
        }
        self.formula = formula_of(&self.project);
        self.formula_trouble = None;
        self.crowd = None;
        self.crowd_key = None;
        self.play_at = 0.0;
        if self.record.as_ref().is_none_or(|r| !self.project.records.iter().any(|x| x.name == *r)) {
            self.record = self.project.records.first().map(|r| r.name.clone());
        }
    }

    /// Another machine with its usual limits. Kept designs and recordings stay.
    pub fn use_source(&mut self, source: Source, name: &str) -> bool {
        let new = match &source {
            Source::Library { id, .. } => Ok(Project { source: source.clone(), ..Project::for_machine(id) }),
            _ => Project::for_plant(source.clone(), name),
        };
        match new {
            Ok(mut p) => {
                p.records = std::mem::take(&mut self.project.records);
                p.notes = std::mem::take(&mut self.project.notes);
                p.kept = std::mem::take(&mut self.project.kept);
                let kind = |s: &Source| s.kind().map(|m| m.id);
                if kind(&source).is_none() || kind(&source) != kind(&self.project.source) {
                    // Gains of another machine say nothing here, but nobody asked to throw them away.
                    p.kept.iter_mut().for_each(|k| k.shown = false);
                }
                if !matches!(source, Source::Library { .. }) {
                    // A model of the same machine: its limits and chip have not changed.
                    p.reality = Reality::keep(&self.project, p.reality);
                }
                if let Source::Measured { of, fit, record, .. } = &source {
                    if let Some(id) = of {
                        // Measured right here: the same machine, only better known.
                        let same = self.project.source.kind().is_some_and(|m| m.id == id);
                        let from = if same { std::mem::take(&mut self.project) } else { Project::for_machine(id) };
                        (p.reality, p.scenario) = (from.reality, from.scenario);
                    } else if let Some(r) = p.records.iter().find(|r| r.name == *record) {
                        fit_to_record(&mut p.reality, &mut p.scenario, fit, r);
                    }
                }
                self.project = p;
                self.fresh();
                true
            }
            Err(e) => {
                self.trouble = Some(e);
                false
            }
        }
    }

    pub fn go_back(&mut self) {
        self.settle(false);
        if let Some(e) = self.undo.pop() {
            let e = self.jump(e);
            self.redo.push(e);
        }
    }

    /// Goes to the project of a step in the history. Returns the step for the way back.
    fn jump(&mut self, e: Entry) -> Entry {
        let project = std::mem::replace(&mut self.project, e.project);
        let place = e.place.map(|p| std::mem::replace(&mut self.place, p));
        self.settled = self.project.clone();
        self.generation += 1;
        self.tune_soon = false;
        self.tune_again = false;
        self.after_jump();
        Entry { what: e.what, project, place }
    }

    pub fn go_forward(&mut self) {
        self.settle(false);
        if let Some(e) = self.redo.pop() {
            let e = self.jump(e);
            self.undo.push(e);
        }
    }

    fn after_jump(&mut self) {
        let other = self.a.key.source != self.project.source;
        if other {
            self.fresh();
        } else {
            self.formula = formula_of(&self.project);
        }
    }

    /// Makes a step in the history out of whatever has changed, once nothing is being pulled any more.
    pub fn settle(&mut self, busy: bool) {
        if busy || self.project == self.settled {
            return;
        }
        let what = describe(&self.settled, &self.project);
        let before = std::mem::replace(&mut self.settled, self.project.clone());
        self.undo.push(Entry { what, project: before, place: None });
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Brings all results up to date. Called once per frame, before anything is drawn.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.cursor = std::mem::take(&mut self.cursor_next);
        self.ghost = self.ghost_next.take();
        if Key::of(&self.project) != self.a.key {
            match Analysis::new(&self.project) {
                Ok(a) => {
                    self.a = a;
                    self.trouble = None;
                }
                Err(e) => self.trouble = Some(e),
            }
        }
        // Kept designs, as far as they are shown.
        let mut old = std::mem::take(&mut self.kept);
        self.hidden.retain(|(o, _)| self.project.kept.iter().any(|k| !k.shown && k.controller == o.controller));
        for k in self.project.kept.iter().filter(|k| k.shown).take(theme::MOST_KEPT) {
            let key = Key { controller: k.controller.clone(), ..self.a.key.clone() };
            let found = old.iter().position(|(o, _)| *o == key);
            let entry = match found {
                Some(i) => old.swap_remove(i),
                None => {
                    let o = Outcome::new(&self.project, &self.a.plant, &k.controller, &self.a.w);
                    (key, o)
                }
            };
            self.kept.push(entry);
        }
        if let Some((r, wish, of)) = self.tuning.poll() {
            let again = std::mem::take(&mut self.tune_again);
            match r {
                _ if again => self.tune(ctx),
                _ if of.generation != self.generation => {}
                // Gains for a machine that is no longer here would be dangerous.
                _ if of.source != self.project.source => self.tune_soon = true,
                _ if of.controller != self.project.controller => self.tell(ctx, "The controller was changed by hand meanwhile, so it was not replaced"),
                Ok(pid) => {
                    self.project.controller.pid = pid;
                    self.project.controller.pid_on = true;
                    let text = format!("Tuned: {} for {}", pid.name(), if wish.goal == polecat_core::tune::Goal::Follow { "following" } else { "holding" });
                    if std::mem::take(&mut self.first_tune) {
                        self.say(true, text);
                    } else {
                        self.tell(ctx, text);
                    }
                }
                Err(e) => {
                    self.tell(ctx, e);
                }
            }
        }
        if let Some((key, rows)) = self.ruling.poll() {
            self.rules = rows;
            self.rules_key = Some(key);
        }
        if let Some((key, r)) = self.crowding.poll() {
            self.crowd = r.ok();
            self.crowd_key = Some(key);
        }
        if let Some((mark, fits)) = self.fitting.poll() {
            if self.chosen_record().is_some_and(|r| mark_of(r) == mark) {
                self.fit_shown = fits.iter().position(|f| f.recommended).unwrap_or(0);
                self.model = None;
            }
            self.fits.retain(|(n, _)| *n != mark);
            self.fits.push((mark, fits));
            if self.fits.len() > 60 {
                self.fits.remove(0);
            }
            if let Some(r) = self.to_fit.pop_front() {
                self.look_for_models(ctx, r);
            }
        }
        self.look_at_record();
    }

    /// Starts the calculations that the visible tables need.
    pub fn keep_tables_fresh(&mut self, ctx: &egui::Context, busy: bool) {
        if busy {
            return;
        }
        if self.set.bottom && self.set.tab == Tab::Rules && !self.ruling.busy() {
            // The rules only depend on the machine and on how it is tested.
            let mut key = (self.a.key.clone(), self.set.rule_form);
            key.0.controller = Controller { feedforward: key.0.controller.feedforward, reference_filter: key.0.controller.reference_filter, ..Default::default() };
            if self.rules_key.as_ref() != Some(&key) {
                let (p, w, form) = (self.project.clone(), self.a.w.clone(), self.set.rule_form);
                let p = Project { records: vec![], ..p };
                self.ruling.start(ctx, move || (key, rule_rows(&p, form, &w)));
            }
        }
        let wanted = self.set.crowd || (self.set.bottom && self.set.tab == Tab::Crowd);
        if wanted && !self.crowding.busy() {
            let key = (self.a.key.clone(), self.set.percent.to_bits(), self.set.runs);
            if self.crowd_key.as_ref() != Some(&key) {
                let (p, g, percent, runs) = (Project { records: vec![], ..self.project.clone() }, self.a.plant.clone(), self.set.percent, self.set.runs);
                self.crowding.start(ctx, move || (key, project::crowd(&p, &g, percent, runs)));
            }
        }
    }

    pub fn crowd_busy(&self) -> bool {
        self.crowding.busy()
    }

    /// Result of a kept design that the charts do not show.
    pub fn hidden_outcome(&mut self, c: &Controller) -> &Outcome {
        let key = Key { controller: c.clone(), ..self.a.key.clone() };
        let at = self.hidden.iter().position(|(k, _)| *k == key).unwrap_or_else(|| {
            self.hidden.retain(|(k, _)| k.controller != key.controller);
            let o = Outcome::new(&self.project, &self.a.plant, c, &self.a.w[..2]);
            self.hidden.push((key, o));
            self.hidden.len() - 1
        });
        &self.hidden[at].1
    }

    pub fn rules_busy(&self) -> bool {
        self.ruling.busy()
    }

    pub fn tune(&mut self, ctx: &egui::Context) {
        if self.tuning.busy() {
            self.tune_again = true;
            return;
        }
        // The machine may have changed a moment ago, before the analysis has seen it.
        let g = self.project.source.tf().unwrap_or_else(|_| self.a.plant.clone());
        let (p, wish) = (Project { records: vec![], ..self.project.clone() }, self.set.wish);
        let stamp = Stamp { generation: self.generation, source: p.source.clone(), controller: p.controller.clone() };
        self.tuning.start(ctx, move || (project::tune(&p, &g, &wish), wish, stamp));
    }

    pub fn fix(&mut self, ctx: &egui::Context, f: &Fix) {
        if f.apply(&mut self.project) {
            return;
        }
        let w = &mut self.set.wish;
        match f {
            Fix::TuneWithIntegral => w.form = if w.form == Form::P || w.form == Form::Pi { Form::Pi } else { Form::Pid },
            Fix::CalmDown => w.ms = (w.ms.min(self.a.chip_margins.ms) - 0.2).clamp(1.2, 1.6),
            _ => {}
        }
        self.tune(ctx);
    }

    /// Keeps the present controller for comparison.
    pub fn keep(&mut self, name: Option<String>) -> String {
        let c = self.project.controller.clone();
        let name = name.unwrap_or_else(|| {
            let kind = if c.pid_on { c.pid.name() } else { "Filter" };
            (1..).map(|i| format!("{kind} {i}")).find(|n| !self.project.kept.iter().any(|k| k.name == *n)).unwrap()
        });
        let shown = self.project.kept.iter().filter(|k| k.shown).count() < theme::MOST_KEPT;
        self.project.kept.push(Kept { name: name.clone(), controller: c, shown });
        name
    }

    pub fn add_record(&mut self, mut r: Record) -> String {
        let base = r.name.clone();
        let mut i = 2;
        while self.project.records.iter().any(|x| x.name == r.name) {
            r.name = format!("{base} {i}");
            i += 1;
        }
        let name = r.name.clone();
        self.project.records.push(Arc::new(r));
        self.record = Some(name.clone());
        name
    }

    pub fn chosen_record(&self) -> Option<&Arc<Record>> {
        let name = self.record.as_ref()?;
        self.project.records.iter().find(|r| r.name == *name)
    }

    pub fn chosen_fits(&self) -> Option<&[Fit]> {
        self.fits_of(self.chosen_record()?)
    }

    /// Models of a recording, once somebody has looked for them.
    pub fn fits_of(&self, r: &Record) -> Option<&[Fit]> {
        let mark = mark_of(r);
        self.fits.iter().find(|(n, _)| *n == mark).map(|(_, f)| f.as_slice())
    }

    /// Looks for models of the chosen recording, after the ones that wait already.
    pub fn fit(&mut self, ctx: &egui::Context) {
        let Some(r) = self.chosen_record().cloned() else { return };
        if !self.fitting.busy() {
            self.look_for_models(ctx, r);
        } else if !self.to_fit.iter().any(|x| mark_of(x) == mark_of(&r)) {
            self.to_fit.push_back(r);
        }
    }

    fn look_for_models(&mut self, ctx: &egui::Context, r: Arc<Record>) {
        self.fitting.start(ctx, move || (mark_of(&r), polecat_core::ident::fit_all(&r)));
    }

    /// What has to be added and subtracted around the controller of a machine that only a file describes.
    pub fn rest_note(&self) -> Option<String> {
        let (u, y) = self.project.source.rest()?;
        let g = self.project.source.signals();
        let n = |x: f64, unit: &str| format!("{} {unit}", polecat_core::tf::tidy(x)).trim_end().to_string();
        let (u, y) = (n(u, &g.input_unit), n(y, &g.output_unit));
        Some(format!("All values count from the working point of the recording.\nSubtract {y} from the measurement and from the reference, and add {u} to the output."))
    }

    pub fn code(&self, l: Language) -> Result<String, String> {
        let recipe = self.a.recipe.as_ref().map_err(Clone::clone)?;
        Ok(codegen::generate(
            &Subject { name: &self.project.name, plant: &self.a.plant, controller: &self.project.controller, recipe, note: &self.rest_note().unwrap_or_default() },
            l,
        ))
    }
}

use polecat_core::sim::Reality;

trait KeepReality {
    fn keep(old: &Project, new: Reality) -> Reality;
}

impl KeepReality for Reality {
    /// Limits of a machine that was measured stay valid for its model.
    fn keep(old: &Project, new: Reality) -> Reality {
        match old.source {
            Source::Formula { .. } => new,
            _ => Reality { sample: new.sample, ..old.reality },
        }
    }
}

/// What to put into the formula field for a project.
pub fn formula_of(p: &Project) -> String {
    match &p.source {
        Source::Formula { text } => text.clone(),
        _ => p.source.tf().map(|g| formula_text(&g)).unwrap_or_default(),
    }
}

/// A transfer function the way it is typed.
pub fn formula_text(g: &polecat_core::Tf) -> String {
    use polecat_core::tf::poly_text;
    let part = |p: &[f64]| {
        let t = poly_text(p, "s");
        let t: String = t
            .replace('²', "^2")
            .replace('³', "^3")
            .replace('⁴', "^4")
            .replace('⁵', "^5")
            .replace('⁶', "^6")
            .replace('⁷', "^7")
            .replace('⁸', "^8")
            .replace('·', "*")
            .replace('−', "-");
        t
    };
    let top = part(&g.num);
    let mut s = if top.contains(' ') { format!("({top})/({})", part(&g.den)) } else { format!("{top}/({})", part(&g.den)) };
    if g.delay > 0.0 {
        s += &format!(" * exp(-{}s)", polecat_core::tf::tidy(g.delay));
    }
    s
}

/// Limits and test of a machine that is only known from a file.
fn fit_to_record(q: &mut Reality, t: &mut polecat_core::sim::Scenario, f: &Fit, r: &Record) {
    use polecat_core::sim::round_nicely;
    let (ul, uh) = crate::plot::bounds(&r.u);
    let (yl, yh) = crate::plot::bounds(&r.y);
    // The rest before the test counts too, even when the recording starts later.
    let (ul, uh) = (ul.min(f.u0), uh.max(f.u0));
    if !(uh > ul && yh > yl) {
        return;
    }
    let most = round_nicely(1.2 * (uh - f.u0).max(f.u0 - ul));
    q.limits_on = true;
    q.u_max = most;
    // What never went below zero probably cannot.
    q.u_min = if ul >= 0.0 { -f.u0 } else { -most };
    t.size = round_nicely(0.5 * (yh - yl));
    t.load = round_nicely(0.1 * most);
    q.resolution = round_nicely(t.size / 1000.0);
}

/// One line for the history that says what has changed.
pub fn describe(a: &Project, b: &Project) -> String {
    use crate::kit::show_number as n;
    let change = |name: &str, x: f64, y: f64| format!("{name}  {} → {}", n(x), n(y));
    if a.source != b.source {
        return match (&a.source, &b.source) {
            (Source::Library { id: i, values: v }, Source::Library { id: j, values: w }) if i == j => {
                let m = polecat_core::plants::find(i);
                let k = v.iter().zip(w).position(|(x, y)| x != y);
                match (m, k) {
                    (Some(m), Some(k)) => change(m.params[k].name, v[k], w[k]),
                    _ => "Machine".into(),
                }
            }
            (_, Source::Library { .. }) => format!("Machine: {}", b.name),
            (_, Source::Formula { text }) => format!("Formula  {}", crate::kit::short(text, 40)),
            (_, Source::Measured { record, .. }) => format!("Model of “{record}”"),
        };
    }
    let (c, d) = (&a.controller, &b.controller);
    if c != d {
        if c.pid != d.pid {
            let (p, q) = (&c.pid, &d.pid);
            let parts: Vec<String> = [("Kp", p.kp, q.kp), ("Ki", p.ki, q.ki), ("Kd", p.kd, q.kd), ("Filter", p.tf, q.tf), ("b", p.b, q.b), ("c", p.c, q.c)]
                .iter()
                .filter(|(_, x, y)| x != y)
                .map(|(s, x, y)| change(s, *x, *y))
                .collect();
            return if parts.len() > 2 {
                format!("{}  {}", q.name(), [("Kp", q.kp), ("Ki", q.ki), ("Kd", q.kd)].iter().filter(|(_, x)| *x != 0.0).map(|(s, x)| format!("{s} {}", n(*x))).collect::<Vec<_>>().join("  "))
            } else {
                parts.join(",  ")
            };
        }
        if c.gain != d.gain {
            return change("Loop gain", c.gain, d.gain);
        }
        if c.pid_on != d.pid_on {
            return if d.pid_on { "PID on".into() } else { "PID off".into() };
        }
        if c.blocks.len() < d.blocks.len() {
            return format!("Added {}", d.blocks.last().map_or("block", |b| b.kind.name()));
        }
        if c.blocks.len() > d.blocks.len() {
            return "Removed a block".into();
        }
        if let Some((x, y)) = c.blocks.iter().zip(&d.blocks).find(|(x, y)| x != y) {
            return match (x.kind.frequency(), y.kind.frequency()) {
                _ if x.on != y.on => format!("{} {}", y.kind.name(), if y.on { "on" } else { "off" }),
                (Some(p), Some(q)) if p != q => change(&format!("{} at", y.kind.name()), p, q),
                _ => format!("{} changed", y.kind.name()),
            };
        }
        if c.feedforward != d.feedforward {
            return "Feedforward".into();
        }
        return change("Reference filter", c.reference_filter, d.reference_filter);
    }
    let (r, s) = (&a.reality, &b.reality);
    if r != s {
        let list = [
            ("Sample time", r.sample, s.sample),
            ("Computing time", r.compute, s.compute),
            ("Jitter", r.jitter, s.jitter),
            ("Lowest output", r.u_min, s.u_min),
            ("Highest output", r.u_max, s.u_max),
            ("Slew rate", r.slew, s.slew),
            ("Dead zone", r.dead_zone, s.dead_zone),
            ("Resolution", r.resolution, s.resolution),
            ("Noise", r.noise, s.noise),
            ("Backlash", r.backlash, s.backlash),
        ];
        let mut diff = list.iter().filter(|(_, x, y)| x != y);
        return match (diff.next(), diff.next()) {
            (Some((name, x, y)), None) => change(name, *x, *y),
            (Some(_), Some(_)) => "Reality: several settings".into(),
            _ if r.limits_on != s.limits_on => format!("Limits {}", if s.limits_on { "on" } else { "off" }),
            _ if r.anti_windup != s.anti_windup => "Integral protection".into(),
            _ => "Reality".into(),
        };
    }
    if a.scenario != b.scenario {
        let (x, y) = (&a.scenario, &b.scenario);
        return if x.shape != y.shape {
            format!("Test: {}", y.shape.name())
        } else if x.size != y.size {
            change("Test size", x.size, y.size)
        } else if x.duration != y.duration {
            change("Test duration", x.duration, y.duration)
        } else if x.load != y.load {
            change("Load", x.load, y.load)
        } else {
            "Test".into()
        };
    }
    if a.kept.len() < b.kept.len() {
        return format!("Kept “{}”", b.kept.last().map_or("", |k| &k.name));
    }
    if a.kept != b.kept {
        return "Kept designs".into();
    }
    if a.records.len() < b.records.len() {
        return format!("Measurement “{}”", b.records.last().map_or("", |r| &r.name));
    }
    if a.records != b.records {
        return "Measurements".into();
    }
    if a.name != b.name { format!("Name: {}", b.name) } else { "Notes".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State::new(Project::default(), Settings::default())
    }

    #[test]
    fn history_goes_back_and_forward() {
        let mut s = state();
        let ctx = egui::Context::default();
        let start = s.project.clone();
        s.project.controller.pid.kp = 3.0;
        s.settle(true);
        assert!(s.undo.is_empty(), "still being pulled");
        s.project.controller.pid.kp = 4.0;
        s.settle(false);
        s.project.controller.gain = 2.0;
        s.settle(false);
        s.settle(false);
        assert_eq!(s.undo.len(), 2);
        assert_eq!(s.undo[0].what, "Kp  1 → 4");
        assert_eq!(s.undo[1].what, "Loop gain  1 → 2");
        s.go_back();
        s.go_back();
        s.go_back();
        assert_eq!(s.project, start);
        s.go_forward();
        s.refresh(&ctx);
        assert_eq!(s.project.controller.pid.kp, 4.0);
        assert_eq!(s.a.key.controller.pid.kp, 4.0);
        s.settle(false);
        assert_eq!(s.redo.len(), 1, "going back is not a change");
    }

    #[test]
    fn a_formula_can_be_edited_for_every_machine() {
        for m in polecat_core::plants::MACHINES {
            let p = Project::for_machine(m.id);
            let g = p.source.tf().unwrap();
            let text = formula_of(&p);
            let h = polecat_core::parse::parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
            for w in [0.1, 1.0, 10.0] {
                let (a, b) = (g.at(w), h.at(w));
                assert!((a - b).norm() < 0.02 * a.norm(), "{}: {text} at {w}: {a} {b}", m.id);
            }
        }
    }

    #[test]
    fn settings_survive_an_older_file() {
        let s: Settings = serde_json::from_str(r#"{"look":"Light","percent":35.0}"#).unwrap();
        assert_eq!(s.look, Look::Light);
        assert_eq!(s.grids[1], Grid::for_step(Step::Design));
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
    }

    #[test]
    fn every_change_has_a_name() {
        let a = Project::default();
        let tests: [(fn(&mut Project), &str); 7] = [
            (|p| p.source = Source::machine("tank"), "Machine: DC gear motor, position"),
            (|p| p.controller.pid.kp = 2.0, "Kp  1 → 2"),
            (|p| p.controller.pid_on = !p.controller.pid_on, "PID off"),
            (|p| p.reality.noise = 0.5, "Noise  0 → 0.5"),
            (|p| p.reality.limits_on = false, "Limits off"),
            (|p| p.scenario.shape = polecat_core::sim::Shape::Sine, "Test: Sine"),
            (|p| p.notes = "x".into(), "Notes"),
        ];
        for (f, name) in tests {
            let mut b = a.clone();
            f(&mut b);
            assert_eq!(describe(&a, &b), name);
        }
    }

    #[test]
    fn kept_designs_get_free_names() {
        let mut s = state();
        assert_eq!(s.keep(None), format!("{} 1", s.project.controller.pid.name()));
        assert_ne!(s.keep(None), s.keep(None));
        for _ in 0..4 {
            s.keep(None);
        }
        s.refresh(&egui::Context::default());
        assert_eq!(s.kept.len(), theme::MOST_KEPT);
    }

    #[test]
    fn the_first_tuning_only_goes_into_the_log() {
        let ctx = egui::Context::default();
        let mut s = State::new(Project::default(), Settings::default());
        let mut tune = |first: bool| {
            s.first_tune = first;
            s.toast = None;
            s.tune(&ctx);
            for _ in 0..4000 {
                s.refresh(&ctx);
                if !s.tuning.busy() {
                    return s.toast.is_some();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("tuning never ends");
        };
        assert!(!tune(true));
        assert!(tune(false));
    }

    #[test]
    fn tuning_always_belongs_to_the_machine_on_the_screen() {
        let ctx = egui::Context::default();
        let mut s = State::new(Project::default(), Settings::default());
        let settle = |s: &mut State| {
            for _ in 0..4000 {
                s.refresh(&ctx);
                if s.tune_soon {
                    s.tune_soon = false;
                    s.tune(&ctx);
                }
                if !s.tuning.busy() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("tuning never ends");
        };
        // Another machine and tuning in the same moment.
        s.open(Project::for_machine("drone-height"), None, "");
        s.tune(&ctx);
        settle(&mut s);
        s.refresh(&ctx);
        assert!(s.a.chip_margins.stable, "{:?}", s.project.controller.pid);
        // Another machine from the list while the tuning runs, which is tuned after that.
        s.tune(&ctx);
        crate::panels::pick_machine(&ctx, &mut s, "maglev");
        settle(&mut s);
        s.refresh(&ctx);
        assert!(s.a.chip_margins.stable, "{:?}", s.project.controller.pid);

        // A file that was opened while the tuning runs keeps its own gains, even for the same machine.
        let mut p = s.project.clone();
        p.controller.pid.kp *= 0.9;
        s.tune(&ctx);
        s.open(p.clone(), None, "");
        settle(&mut s);
        assert_eq!(s.project, p);
        // So do gains that somebody has set by hand meanwhile.
        s.tune(&ctx);
        s.project.controller.pid.kp *= 1.01;
        let p = s.project.clone();
        settle(&mut s);
        assert_eq!(s.project, p);
        assert!(s.toast.as_ref().unwrap().0.contains("by hand"));
    }

    #[test]
    fn recordings_never_share_their_models() {
        let ctx = egui::Context::default();
        let mut s = state();
        let answer = |k: f64| {
            let u: Vec<f64> = (0..300).map(|i| if i < 20 { 0.0 } else { 1.0 }).collect();
            let y = (0..300).map(|i| if i < 20 { 0.0 } else { k * (1.0 - (-(i - 20) as f64 / 40.0).exp()) }).collect();
            Record { name: "Step".into(), dt: 0.01, u, y, ..Default::default() }
        };
        let gain = |s: &mut State| {
            while s.fitting.busy() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.refresh(&ctx);
            }
            s.refresh(&ctx);
            s.chosen_fits().unwrap()[0].tf.dc_gain()
        };
        s.add_record(answer(2.0));
        s.settle(false);
        s.fit(&ctx);
        assert!((gain(&mut s) - 2.0).abs() < 0.05);
        // Another recording with the same name, after the first one was taken back.
        s.go_back();
        s.add_record(answer(5.0));
        assert!(s.chosen_fits().is_none() && s.model_line().is_none());
        s.fit(&ctx);
        // A third one before the second is finished.
        s.add_record(answer(9.0));
        s.fit(&ctx);
        assert!((gain(&mut s) - 9.0).abs() < 0.2);
        s.record = Some("Step".into());
        assert!((gain(&mut s) - 5.0).abs() < 0.1);
    }

    #[test]
    fn another_machine_keeps_the_kept_designs() {
        let ctx = egui::Context::default();
        let mut s = state();
        s.keep(Some("good one".into()));
        s.use_source(Source::machine("tank"), "");
        s.refresh(&ctx);
        assert_eq!(s.project.kept.len(), 1);
        assert!(!s.project.kept[0].shown && s.kept.is_empty());
        let c = s.project.kept[0].controller.clone();
        assert!(s.hidden_outcome(&c).real.is_some());
        assert_eq!(s.hidden.len(), 1);
        s.hidden_outcome(&c);
        assert_eq!(s.hidden.len(), 1);
    }

    #[test]
    fn a_measured_machine_keeps_its_units_and_its_test() {
        let ctx = egui::Context::default();
        let mut s = State::new(Project::for_machine("dc-speed"), Settings::default());
        let wait = |s: &mut State| {
            while s.fitting.busy() || s.tuning.busy() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.refresh(&ctx);
            }
            s.refresh(&ctx);
        };
        let before = (s.project.scenario, s.project.reality);
        let t = s.a.alone.clone().unwrap();
        let r = Record { name: "Test".into(), dt: t.t[1] - t.t[0], u: t.u, y: t.y, ..Default::default() };
        s.record = Some(s.add_record(r.clone()));
        s.fit(&ctx);
        wait(&mut s);
        crate::board::use_fit(&ctx, &mut s, 0);
        wait(&mut s);
        assert_eq!(s.project.source.signals().output_unit, "rad/s");
        assert_eq!((s.project.scenario, s.project.reality), before);
        assert!(!s.tune_soon, "{:?}", s.project.source);
        assert!(s.a.chip_margins.stable, "{:?} {:?} {:?}", s.toast, s.project.controller.pid, s.project.source);
        // The same table from a file could be any machine.
        let origin = polecat_core::ident::Origin::File { input: "Spannung".into(), input_unit: "V".into(), output: "Drehzahl".into(), output_unit: "rpm".into() };
        s.add_record(Record { origin, ..r });
        s.fit(&ctx);
        wait(&mut s);
        crate::board::use_fit(&ctx, &mut s, 0);
        wait(&mut s);
        assert_eq!(s.project.source.signals().output_unit, "rpm");
        assert_eq!(s.project.source.kind().map(|m| m.id), None);
        assert!(s.project.scenario.size > 5.0 && s.a.chip_margins.stable, "{:?}", s.project.scenario);
    }
}
