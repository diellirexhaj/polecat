//! Writes the finished controller as source code. All languages do the same steps in the same order as
//! [`crate::controller::Digital::step`]; the tests compile them and compare the numbers.

use crate::controller::{Controller, Recipe};
use crate::tf::{Tf, tidy};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Language {
    C,
    Arduino,
    Rust,
    Python,
    StructuredText,
    /// The design itself, to check it with python-control.
    PythonCheck,
    Matlab,
}

impl Language {
    pub const ALL: [Language; 7] = [
        Language::Arduino,
        Language::C,
        Language::Rust,
        Language::Python,
        Language::StructuredText,
        Language::PythonCheck,
        Language::Matlab,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Language::C => "C",
            Language::Arduino => "Arduino",
            Language::Rust => "Rust",
            Language::Python => "Python",
            Language::StructuredText => "PLC (Structured Text)",
            Language::PythonCheck => "python-control script",
            Language::Matlab => "MATLAB script",
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Language::C => "controller.h",
            Language::Arduino => "controller.ino",
            Language::Rust => "controller.rs",
            Language::Python => "controller.py",
            Language::StructuredText => "controller.st",
            Language::PythonCheck => "check_design.py",
            Language::Matlab => "check_design.m",
        }
    }
}

pub struct Subject<'a> {
    pub name: &'a str,
    pub plant: &'a Tf,
    pub controller: &'a Controller,
    pub recipe: &'a Recipe,
    /// More lines for the comment at the top.
    pub note: &'a str,
}

pub fn generate(s: &Subject, language: Language) -> String {
    match language {
        Language::C => c(s),
        Language::Arduino => arduino(s),
        Language::Rust => rust(s),
        Language::Python => python(s),
        Language::StructuredText => structured_text(s),
        Language::PythonCheck => python_check(s),
        Language::Matlab => matlab(s),
    }
}

/// Which parts of the arithmetic this controller needs.
struct Uses {
    filter: bool,
    integral: bool,
    derivative: bool,
    sections: usize,
    feedforward: bool,
    acceleration: bool,
    limits: bool,
}

impl Uses {
    fn of(k: &Recipe) -> Uses {
        Uses {
            filter: k.reference_keep != 0.0,
            integral: k.ki_half != 0.0,
            derivative: k.d_gain != 0.0,
            sections: k.sections.len(),
            feedforward: k.ff_reference != 0.0 || k.ff_velocity != 0.0 || k.ff_acceleration != 0.0,
            acceleration: k.ff_acceleration != 0.0,
            limits: k.u_min.is_finite() || k.u_max.is_finite(),
        }
    }

    fn history(&self) -> bool {
        self.feedforward
    }
}

/// Shortest text that reads back as the same number, valid in all languages here.
fn num(x: f64) -> String {
    format!("{x:?}")
}

fn time_text(ts: f64) -> String {
    if ts >= 0.999 {
        format!("{} s", tidy(ts))
    } else if ts >= 0.999e-3 {
        format!("{} ms", tidy(ts * 1e3))
    } else {
        format!("{} µs", tidy(ts * 1e6))
    }
}

/// A real literal for a PLC, which always wants a decimal point.
fn plc(x: f64) -> String {
    let t = num(x);
    match t.split_once('e') {
        Some((m, e)) => format!("{m}{}E{e}", if m.contains('.') { "" } else { ".0" }),
        None => t,
    }
}

fn header(s: &Subject) -> Vec<String> {
    let c = s.controller;
    let mut v = vec![
        format!("Controller \"{}\", made with Polecat.", s.name),
        String::new(),
        format!("Machine:  G(s) = {}", s.plant),
    ];
    if c.pid_on {
        let p = c.pid;
        v.push(format!(
            "{:<10}kp = {}, ki = {}, kd = {}, derivative filter {} s",
            format!("{}:", p.name()),
            tidy(p.kp),
            tidy(p.ki),
            tidy(p.kd),
            tidy(p.tf)
        ));
    }
    for b in c.blocks.iter().filter(|b| b.on) {
        v.push(format!("{:<10}{}", format!("{}:", b.kind.name()), b.kind.transfer()));
    }
    if c.gain != 1.0 {
        v.push(format!("Gain:     {}", tidy(c.gain)));
    }
    v.push(String::new());
    v.push(format!("Call step() every {}. A different timing changes the behaviour.", time_text(s.recipe.ts)));
    v.extend(s.note.lines().map(String::from));
    // Names come from people and files. In a comment they must not end the line or the comment.
    v.iter().map(|l| l.replace(char::is_control, " ").replace("*/", "* /").replace("/*", "/ *").replace("*)", "* )").replace("(*", "( *")).collect()
}

fn c_core(s: &Subject, real: &str) -> String {
    let (k, u) = (s.recipe, Uses::of(s.recipe));
    let mut o = String::new();
    let _ = writeln!(o, "typedef {real} ctl_real;\n");
    let _ = writeln!(o, "#define CTL_SAMPLE_TIME {}  /* seconds */\n", num(k.ts));
    let mut constant = |name: &str, v: f64, note: &str| {
        let note = if note.is_empty() { String::new() } else { format!("  /* {note} */") };
        let _ = writeln!(o, "static const ctl_real {name} = {};{note}", num(v));
    };
    constant("CTL_GAIN", k.gain, "");
    constant("CTL_KP", k.kp, "");
    if u.integral {
        constant("CTL_KI_HALF", k.ki_half, "ki * sample time / 2");
    }
    if u.derivative {
        constant("CTL_D_KEEP", k.d_keep, "(2 tf - ts) / (2 tf + ts)");
        constant("CTL_D_GAIN", k.d_gain, "2 kd / (2 tf + ts)");
        constant("CTL_C", k.c, "part of the reference the derivative sees");
    }
    constant("CTL_B", k.b, "part of the reference the proportional part sees");
    if u.filter {
        constant("CTL_R_KEEP", k.reference_keep, "smoothing of the reference");
    }
    if u.feedforward {
        constant("CTL_FF_R", k.ff_reference, "feedforward");
        constant("CTL_FF_V", k.ff_velocity, "speed, per sample");
        if u.acceleration {
            constant("CTL_FF_A", k.ff_acceleration, "acceleration, per sample squared");
        }
    }
    if u.limits {
        constant("CTL_MIN", k.u_min.max(-1e30), "limits of the actuator");
        constant("CTL_MAX", k.u_max.min(1e30), "");
        if k.back != 0.0 {
            constant("CTL_BACK", k.back, "how fast the integral recovers from a limit");
        }
    }
    if u.sections > 0 {
        let _ = writeln!(o, "\n/* Filters: b0, b1, b2, a1, a2 */");
        let _ = writeln!(o, "static const ctl_real CTL_SOS[{}][5] = {{", u.sections);
        for q in &k.sections {
            let _ = writeln!(o, "    {{ {}, {}, {}, {}, {} }},", num(q.b0), num(q.b1), num(q.b2), num(q.a1), num(q.a2));
        }
        let _ = writeln!(o, "}};");
    }

    let _ = writeln!(o, "\ntypedef struct {{");
    let mut field = |name: &str| {
        let _ = writeln!(o, "    ctl_real {name};");
    };
    if u.filter || u.history() {
        field("r");
    }
    if u.history() {
        field("r1");
        if u.acceleration {
            field("r2");
        }
    }
    if u.integral {
        field("e1");
    }
    field("integral");
    if u.derivative {
        field("ed1");
        field("d");
    }
    if u.sections > 0 {
        field(&format!("s[{}][2]", u.sections));
    }
    let _ = writeln!(o, "}} ctl_t;\n");

    let _ = writeln!(o, "/* Call once before the loop starts, with the present measurement. */");
    let _ = writeln!(o, "static void ctl_reset(ctl_t *c, ctl_real y)\n{{");
    let mut line = |t: &str| {
        let _ = writeln!(o, "    {t}");
    };
    if u.sections > 0 {
        line("int i;");
    }
    if u.filter || u.history() {
        line("c->r = y;");
    }
    if u.history() {
        line("c->r1 = y;");
        if u.acceleration {
            line("c->r2 = y;");
        }
    }
    if u.integral {
        line("c->e1 = 0;");
    }
    line("c->integral = CTL_KP * (1 - CTL_B) * y;");
    if u.derivative {
        line("c->ed1 = (CTL_C - 1) * y;");
        line("c->d = 0;");
    }
    if u.sections > 0 {
        line(&format!("for (i = 0; i < {}; i++) c->s[i][0] = c->s[i][1] = 0;", u.sections));
    }
    let _ = writeln!(o, "}}\n");

    let _ = writeln!(o, "/* One sample: where it should be and where it is, returns the command for the actuator. */");
    let _ = writeln!(o, "static ctl_real ctl_step(ctl_t *c, ctl_real reference, ctl_real y)\n{{");
    let mut line = |t: &str| {
        let _ = writeln!(o, "    {t}");
    };
    line("/* A broken sensor (not a number) must not move anything. */");
    line(&format!("if (!(reference - y < 1e30 && reference - y > -1e30)) return {};", num(k.calm())));
    if u.filter {
        line("ctl_real r = c->r = CTL_R_KEEP * c->r + (1 - CTL_R_KEEP) * reference;");
    } else {
        line("ctl_real r = reference;");
    }
    if u.integral {
        line("ctl_real e = r - y;");
        line("ctl_real integral = c->integral + CTL_KI_HALF * (e + c->e1);");
    } else {
        line("ctl_real integral = c->integral;");
    }
    if u.derivative {
        line("ctl_real ed = CTL_C * r - y;");
    }
    line("ctl_real v, u;");
    if u.sections > 0 {
        line("int i;");
    }
    line("");
    if u.derivative {
        line("c->d = CTL_D_KEEP * c->d + CTL_D_GAIN * (ed - c->ed1);");
        line("c->ed1 = ed;");
    }
    line(&format!("v = CTL_KP * (CTL_B * r - y) + integral{};", if u.derivative { " + c->d" } else { "" }));
    if u.sections > 0 {
        line(&format!("for (i = 0; i < {}; i++) {{", u.sections));
        line("    const ctl_real *q = CTL_SOS[i];");
        line("    ctl_real out = q[0] * v + c->s[i][0];");
        line("    c->s[i][0] = q[1] * v - q[3] * out + c->s[i][1];");
        line("    c->s[i][1] = q[2] * v - q[4] * out;");
        line("    v = out;");
        line("}");
    }
    line("v = CTL_GAIN * v;");
    if u.feedforward {
        line("v += CTL_FF_R * r + CTL_FF_V * (r - c->r1);");
        if u.acceleration {
            line("v += CTL_FF_A * (r - 2 * c->r1 + c->r2);");
            line("c->r2 = c->r1;");
        }
        line("c->r1 = r;");
    }
    line(&format!("if (!(v < 1e30 && v > -1e30)) return {};", num(k.calm())));
    line("u = v;");
    if u.limits {
        line("if (u < CTL_MIN) u = CTL_MIN;");
        line("if (u > CTL_MAX) u = CTL_MAX;");
    }
    if u.integral {
        line("");
        if u.limits && k.hold {
            line("/* At the limit the integral only moves back, never further out. */");
            let sign = if k.integral_sign < 0.0 { "<" } else { ">" };
            line(&format!("if (!((v - u) * e {sign} 0)) c->integral = integral;"));
        } else if u.limits && k.back != 0.0 {
            line("c->integral = integral + CTL_BACK * (u - v);");
        } else {
            line("c->integral = integral;");
        }
        line("c->e1 = e;");
    }
    line("return u;");
    let _ = writeln!(o, "}}");
    o
}

fn c_comment(lines: &[String]) -> String {
    let mut o = String::from("/*\n");
    for l in lines {
        let _ = writeln!(o, "{}", format!(" * {l}").trim_end());
    }
    o.push_str(" */\n");
    o
}

fn c(s: &Subject) -> String {
    let mut o = c_comment(&header(s));
    o.push_str("#ifndef POLECAT_CONTROLLER_H\n#define POLECAT_CONTROLLER_H\n\n");
    o.push_str("/* float is enough for most machines. Use double on chips that have it. */\n");
    o.push_str("#ifndef CTL_REAL\n#define CTL_REAL float\n#endif\n");
    o.push_str(&c_core(s, "CTL_REAL"));
    o.push_str("\n#endif\n");
    o
}

fn arduino(s: &Subject) -> String {
    let mut o = c_comment(&header(s));
    o.push('\n');
    if s.recipe.ts < 0.999e-3 {
        let who = if s.recipe.ts < 0.199e-3 { "Most boards are too slow" } else { "An Uno, Nano or Mega is too slow" };
        let _ = writeln!(o, "/* Attention: {who} for one step every {}. */\n", time_text(s.recipe.ts));
    }
    o.push_str(&c_core(s, "float"));
    let us = (s.recipe.ts * 1e6).round().max(1.0);
    let _ = write!(
        o,
        r#"
/* ---- Change these two functions for your machine. ---- */

float readSensor() {{
  /* Return the measurement in the unit of the design, for example an angle in rad. */
  return analogRead(A0) * (5.0f / 1023.0f);
}}

void writeActuator(float u) {{
  /* u is in the unit of the design. This example drives an H-bridge with PWM and direction. */
  const float full = {full};  /* the command that means full power */
  float duty = u / full * 255.0f;
  if (duty > 255) duty = 255;
  if (duty < -255) duty = -255;
  digitalWrite(8, duty >= 0 ? HIGH : LOW);
  analogWrite(9, (int)(duty >= 0 ? duty : -duty));
}}

/* ------------------------------------------------------ */

static ctl_t controller;
static float target = 0;
static const unsigned long PERIOD_US = {us}UL;
static unsigned long next_us;

/* Type a number into the serial monitor and press Enter to set a new target (line ending: New Line).
   The number is collected letter by letter, because waiting for it would stop the control loop. */
void readTarget() {{
  static char text[16];
  static unsigned char n = 0;
  while (Serial.available()) {{
    char c = Serial.read();
    if (c != '\n' && c != '\r') {{
      if (n < sizeof(text) - 1) text[n++] = c;
      else text[0] = '?';  /* too long for a number */
      continue;
    }}
    text[n] = 0;
    char *end;
    float x = strtod(text, &end);
    if (n > 0 && *end == 0) target = x;
    n = 0;
  }}
}}

void setup() {{
  Serial.begin(115200);
  pinMode(8, OUTPUT);
  pinMode(9, OUTPUT);
  target = readSensor();
  ctl_reset(&controller, target);
  next_us = micros();
}}

void loop() {{
  readTarget();

  unsigned long now = micros();
  if ((long)(now - next_us) >= 0) {{
    next_us += PERIOD_US;
    /* More than one step late: go on from here. Catching up would run many steps at once. */
    if ((long)(now - next_us) >= 0) next_us = now + PERIOD_US;
    writeActuator(ctl_step(&controller, target, readSensor()));
  }}
}}
"#,
        full = num(if s.recipe.u_max.is_finite() { s.recipe.u_max.abs().max(s.recipe.u_min.abs().min(1e30)) } else { 1.0 }),
    );
    o
}

fn rust(s: &Subject) -> String {
    let (k, u) = (s.recipe, Uses::of(s.recipe));
    let mut o = String::new();
    for l in header(s) {
        let _ = writeln!(o, "{}", format!("//! {l}").trim_end());
    }
    o.push_str("//!\n//! No allocation and no std, so it runs on microcontrollers.\n\n");
    let _ = writeln!(o, "pub type Real = f32;\n\npub const SAMPLE_TIME: Real = {};", num(k.ts));
    let mut constant = |name: &str, v: f64| {
        let _ = writeln!(o, "const {name}: Real = {};", num(v));
    };
    constant("GAIN", k.gain);
    constant("KP", k.kp);
    constant("B", k.b);
    if u.integral {
        constant("KI_HALF", k.ki_half);
    }
    if u.derivative {
        constant("D_KEEP", k.d_keep);
        constant("D_GAIN", k.d_gain);
        constant("C", k.c);
    }
    if u.filter {
        constant("R_KEEP", k.reference_keep);
    }
    if u.feedforward {
        constant("FF_R", k.ff_reference);
        constant("FF_V", k.ff_velocity);
        constant("FF_A", k.ff_acceleration);
    }
    if u.limits {
        constant("MIN", k.u_min.max(-1e30));
        constant("MAX", k.u_max.min(1e30));
        if k.back != 0.0 {
            constant("BACK", k.back);
        }
    }
    if u.sections > 0 {
        let _ = writeln!(o, "/// Filters: b0, b1, b2, a1, a2\nconst SOS: [[Real; 5]; {}] = [", u.sections);
        for q in &k.sections {
            let _ = writeln!(o, "    [{}, {}, {}, {}, {}],", num(q.b0), num(q.b1), num(q.b2), num(q.a1), num(q.a2));
        }
        o.push_str("];\n");
    }
    o.push_str("\n#[derive(Clone, Copy, Debug)]\npub struct Controller {\n    integral: Real,\n");
    let mut fields = vec![];
    if u.filter || u.history() {
        fields.push("r");
    }
    if u.history() {
        fields.extend(["r1", "r2"]);
    }
    if u.integral {
        fields.push("e1");
    }
    if u.derivative {
        fields.extend(["ed1", "d"]);
    }
    for f in &fields {
        let _ = writeln!(o, "    {f}: Real,");
    }
    if u.sections > 0 {
        let _ = writeln!(o, "    s: [[Real; 2]; {}],", u.sections);
    }
    o.push_str("}\n\nimpl Controller {\n    /// Starts calmly at the present measurement.\n    pub fn new(y: Real) -> Self {\n        Controller {\n            integral: KP * (1.0 - B) * y,\n");
    for f in &fields {
        let v = match *f {
            "r" | "r1" | "r2" => "y",
            "ed1" => "(C - 1.0) * y",
            _ => "0.0",
        };
        let _ = writeln!(o, "            {}{},", f, if v == *f { String::new() } else { format!(": {v}") });
    }
    if u.sections > 0 {
        let _ = writeln!(o, "            s: [[0.0; 2]; {}],", u.sections);
    }
    o.push_str("        }\n    }\n\n    /// One sample: where it should be and where it is, returns the command for the actuator.\n    pub fn step(&mut self, reference: Real, y: Real) -> Real {\n");
    let mut line = |t: &str| {
        let _ = writeln!(o, "        {t}");
    };
    line("// A broken sensor (not a number) must not move anything.");
    line("if !(reference - y).is_finite() {");
    line(&format!("    return {};", num(k.calm())));
    line("}");
    if u.filter {
        line("self.r = R_KEEP * self.r + (1.0 - R_KEEP) * reference;");
        line("let r = self.r;");
    } else {
        line("let r = reference;");
    }
    if u.integral {
        line("let e = r - y;");
        line("let integral = self.integral + KI_HALF * (e + self.e1);");
    } else {
        line("let integral = self.integral;");
    }
    if u.derivative {
        line("let ed = C * r - y;");
        line("self.d = D_KEEP * self.d + D_GAIN * (ed - self.ed1);");
        line("self.ed1 = ed;");
    }
    let mutable = if u.sections > 0 || u.feedforward { "mut " } else { "" };
    let d = if u.derivative { " + self.d" } else { "" };
    if u.sections > 0 {
        line(&format!("let mut v = KP * (B * r - y) + integral{d};"));
        line("for (q, s) in SOS.iter().zip(self.s.iter_mut()) {");
        line("    let out = q[0] * v + s[0];");
        line("    s[0] = q[1] * v - q[3] * out + s[1];");
        line("    s[1] = q[2] * v - q[4] * out;");
        line("    v = out;");
        line("}");
        line("v *= GAIN;");
    } else {
        line(&format!("let {mutable}v = GAIN * (KP * (B * r - y) + integral{d});"));
    }
    if u.feedforward {
        line("v += FF_R * r + FF_V * (r - self.r1) + FF_A * (r - 2.0 * self.r1 + self.r2);");
        line("self.r2 = self.r1;");
        line("self.r1 = r;");
    }
    line("if !(v.abs() < 1e30) {");
    line(&format!("    return {};", num(k.calm())));
    line("}");
    line(if u.limits { "let u = v.max(MIN).min(MAX);" } else { "let u = v;" });
    if u.integral {
        if u.limits && k.hold {
            let sign = if k.integral_sign < 0.0 { "<" } else { ">" };
            line("// At the limit the integral only moves back, never further out.");
            line(&format!("let pushes = (v - u) * e {sign} 0.0;"));
            line("if !pushes {");
            line("    self.integral = integral;");
            line("}");
        } else if u.limits && k.back != 0.0 {
            line("self.integral = integral + BACK * (u - v);");
        } else {
            line("self.integral = integral;");
        }
        line("self.e1 = e;");
    }
    line("u");
    o.push_str("    }\n}\n");
    o
}

fn python(s: &Subject) -> String {
    let (k, u) = (s.recipe, Uses::of(s.recipe));
    let mut o = String::from("\"\"\"");
    for l in header(s) {
        let _ = writeln!(o, "{}", l.replace('\\', "\\\\").replace('"', "'"));
    }
    o.push_str("\"\"\"\n\n");
    let _ = writeln!(o, "SAMPLE_TIME = {}  # seconds\n\n", num(k.ts));
    o.push_str("class Controller:\n");
    if u.sections > 0 {
        o.push_str("    # Filters: b0, b1, b2, a1, a2\n    SOS = [\n");
        for q in &k.sections {
            let _ = writeln!(o, "        ({}, {}, {}, {}, {}),", num(q.b0), num(q.b1), num(q.b2), num(q.a1), num(q.a2));
        }
        o.push_str("    ]\n\n");
    }
    o.push_str("    def __init__(self, y=0.0):\n        \"\"\"Starts calmly at the present measurement.\"\"\"\n");
    let mut line = |t: &str| {
        let _ = writeln!(o, "        {t}");
    };
    line("self.r = self.r1 = self.r2 = y");
    line("self.e1 = 0.0");
    line(&format!("self.ed1 = {} * y", num(k.c - 1.0)));
    line(&format!("self.integral = {} * y", num(k.kp * (1.0 - k.b))));
    line("self.d = 0.0");
    if u.sections > 0 {
        line("self.s = [[0.0, 0.0] for _ in self.SOS]");
    }
    o.push_str("\n    def step(self, reference, y):\n        \"\"\"One sample: returns the command for the actuator.\"\"\"\n");
    let mut line = |t: &str| {
        let _ = writeln!(o, "        {t}");
    };
    line("# A broken sensor (not a number) must not move anything.");
    line("if not abs(reference - y) < 1e30:");
    line(&format!("    return {}", num(k.calm())));
    if u.filter {
        line(&format!("self.r = {} * self.r + {} * reference", num(k.reference_keep), num(1.0 - k.reference_keep)));
        line("r = self.r");
    } else {
        line("r = reference");
    }
    line("e = r - y");
    line(&format!("integral = self.integral + {} * (e + self.e1)", num(k.ki_half)));
    if u.derivative {
        line(&format!("ed = {} * r - y", num(k.c)));
        line(&format!("self.d = {} * self.d + {} * (ed - self.ed1)", num(k.d_keep), num(k.d_gain)));
        line("self.ed1 = ed");
    }
    line(&format!("v = {} * ({} * r - y) + integral + self.d", num(k.kp), num(k.b)));
    if u.sections > 0 {
        line("for (b0, b1, b2, a1, a2), s in zip(self.SOS, self.s):");
        line("    out = b0 * v + s[0]");
        line("    s[0] = b1 * v - a1 * out + s[1]");
        line("    s[1] = b2 * v - a2 * out");
        line("    v = out");
    }
    line(&format!("v *= {}", num(k.gain)));
    if u.feedforward {
        line(&format!(
            "v += {} * r + {} * (r - self.r1) + {} * (r - 2 * self.r1 + self.r2)",
            num(k.ff_reference),
            num(k.ff_velocity),
            num(k.ff_acceleration)
        ));
    }
    line("self.r2, self.r1 = self.r1, r");
    line("if not abs(v) < 1e30:");
    line(&format!("    return {}", num(k.calm())));
    if u.limits {
        line(&format!("u = min(max(v, {}), {})", num(k.u_min.max(-1e30)), num(k.u_max.min(1e30))));
    } else {
        line("u = v");
    }
    if u.limits && k.hold {
        line("# At the limit the integral only moves back, never further out.");
        line(&format!("if not (v - u) * e {} 0:", if k.integral_sign < 0.0 { "<" } else { ">" }));
        line("    self.integral = integral");
    } else if u.limits && k.back != 0.0 {
        line(&format!("self.integral = integral + {} * (u - v)", num(k.back)));
    } else {
        line("self.integral = integral");
    }
    line("self.e1 = e");
    line("return u");
    o
}

fn structured_text(s: &Subject) -> String {
    let num = plc;
    let (k, u) = (s.recipe, Uses::of(s.recipe));
    let mut o = String::from("(*\n");
    for l in header(s) {
        let _ = writeln!(o, "{}", format!("   {l}").trim_end());
    }
    o.push_str("   Call the block in a task with exactly this interval. The first call only looks at the\n   measurement, and so does every call with Reset.\n*)\nFUNCTION_BLOCK FB_Controller\nVAR_INPUT\n    Reference : LREAL;\n    Measured  : LREAL;\n    Reset     : BOOL;\nEND_VAR\nVAR_OUTPUT\n    Command   : LREAL;\nEND_VAR\nVAR\n");
    o.push_str("    started : BOOL;\n    r, r1, r2, e, e1, ed, ed1, d, integral, integralNew, v, out : LREAL;\n");
    for i in 0..u.sections {
        let _ = writeln!(o, "    s{i}a, s{i}b : LREAL;");
    }
    o.push_str("END_VAR\n\nIF Reset OR NOT started THEN\n    started := TRUE;\n    r := Measured; r1 := Measured; r2 := Measured;\n    e1 := 0.0; d := 0.0;\n");
    let _ = writeln!(o, "    ed1 := {} * Measured;", num(k.c - 1.0));
    let _ = writeln!(o, "    integral := {} * Measured;", num(k.kp * (1.0 - k.b)));
    for i in 0..u.sections {
        let _ = writeln!(o, "    s{i}a := 0.0; s{i}b := 0.0;");
    }
    let _ = writeln!(o, "    Command := {};\n    RETURN;\nEND_IF;\n", num(k.calm()));
    let mut line = |t: String| {
        let _ = writeln!(o, "{t}");
    };
    line("(* A broken sensor must not move anything. *)".into());
    line(format!("IF NOT (ABS(Reference - Measured) < 1.0E30) THEN\n    Command := {};\n    RETURN;\nEND_IF;", num(k.calm())));
    line(format!("r := {} * r + {} * Reference;", num(k.reference_keep), num(1.0 - k.reference_keep)));
    line("e := r - Measured;".into());
    line(format!("ed := {} * r - Measured;", num(k.c)));
    line(format!("d := {} * d + {} * (ed - ed1);", num(k.d_keep), num(k.d_gain)));
    line(format!("integralNew := integral + {} * (e + e1);", num(k.ki_half)));
    line(format!("v := {} * ({} * r - Measured) + integralNew + d;", num(k.kp), num(k.b)));
    for (i, q) in k.sections.iter().enumerate() {
        line(format!("out := {} * v + s{i}a;", num(q.b0)));
        line(format!("s{i}a := {} * v - ({}) * out + s{i}b;", num(q.b1), num(q.a1)));
        line(format!("s{i}b := {} * v - ({}) * out;", num(q.b2), num(q.a2)));
        line("v := out;".into());
    }
    line(format!("v := {} * v;", num(k.gain)));
    if u.feedforward {
        line(format!(
            "v := v + {} * r + {} * (r - r1) + {} * (r - 2.0 * r1 + r2);",
            num(k.ff_reference),
            num(k.ff_velocity),
            num(k.ff_acceleration)
        ));
    }
    line(format!("IF NOT (ABS(v) < 1.0E30) THEN\n    Command := {};\n    RETURN;\nEND_IF;", num(k.calm())));
    if u.limits {
        line(format!("Command := LIMIT({}, v, {});", num(k.u_min.max(-1e30)), num(k.u_max.min(1e30))));
    } else {
        line("Command := v;".into());
    }
    if u.limits && k.hold {
        line("(* At the limit the integral only moves back, never further out. *)".into());
        line(format!("IF NOT ((v - Command) * e {} 0.0) THEN", if k.integral_sign < 0.0 { "<" } else { ">" }));
        line("    integral := integralNew;".into());
        line("END_IF;".into());
    } else {
        line(format!("integral := integralNew + {} * (Command - v);", num(k.back)));
    }
    line("e1 := e;\ned1 := ed;\nr2 := r1;\nr1 := r;\nEND_FUNCTION_BLOCK".into());
    o
}

fn list(p: &[f64], sep: &str) -> String {
    p.iter().map(|x| num(*x)).collect::<Vec<_>>().join(sep)
}

/// From the reference to the output, with everything that acts on the reference. The dead time is
/// approximated. The text says what is in it.
fn answer(s: &Subject) -> (Tf, &'static str) {
    use crate::poly::{add, mul};
    let (c, cr, g) = (s.controller.transfer(), s.controller.reference_transfer(), s.plant.pade(3));
    let f = s.controller.feedforward;
    let den = add(&mul(&c.den, &g.den), &mul(&c.num, &g.num));
    let filter = [s.controller.reference_filter.max(0.0), 1.0];
    let whole = |ahead: &[f64]| Tf::new(&mul(&add(&cr.num, &mul(ahead, &cr.den)), &g.num), &mul(&den, &filter));
    let t = whole(&[f.acceleration, f.velocity, f.reference]);
    if t.relative_degree() >= 0 {
        (t, "From the reference to the output, with its weights, its filter and the feedforward.")
    } else {
        (whole(&[0.0]), "From the reference to the output, with its weights and its filter, but without the feedforward.")
    }
}

fn python_check(s: &Subject) -> String {
    let c = s.controller.transfer();
    let mut o = String::from("\"\"\"Checks a design from Polecat with python-control (pip install control matplotlib).\"\"\"\n\n");
    o.push_str("import control as ct\nimport matplotlib.pyplot as plt\n\n");
    let _ = writeln!(o, "# G(s) = {}", s.plant);
    let _ = writeln!(o, "plant = ct.tf([{}], [{}])", list(&s.plant.num, ", "), list(&s.plant.den, ", "));
    if s.plant.delay > 0.0 {
        let _ = writeln!(o, "plant = plant * ct.tf(*ct.pade({}, 5))  # dead time, approximated", num(s.plant.delay));
    }
    let _ = writeln!(o, "controller = ct.tf([{}], [{}])", list(&c.num, ", "), list(&c.den, ", "));
    o.push_str(
        "loop = controller * plant\n\ngm, pm, _, wcp, wcg, wcm = ct.stability_margins(loop)\nprint(f\"gain margin  {ct.mag2db(gm):.2f} dB at {wcp:.4g} rad/s\")\nprint(f\"phase margin {pm:.2f} deg at {wcg:.4g} rad/s\")\n\nplt.figure()\nct.bode_plot(loop, display_margins=True)\n\n",
    );
    let (t, what) = answer(s);
    let _ = writeln!(o, "# {what}\nclosed = ct.tf([{}], [{}])", list(&t.num, ", "), list(&t.den, ", "));
    o.push_str(
        "plt.figure()\nt, y = ct.step_response(closed)\nplt.plot(t, y)\nplt.grid(True)\nplt.xlabel(\"time [s]\")\nplt.show()\n",
    );
    o
}

fn matlab(s: &Subject) -> String {
    let c = s.controller.transfer();
    let mut o = String::from("% Checks a design from Polecat. Needs the Control System Toolbox.\n");
    let _ = writeln!(o, "% G(s) = {}", s.plant);
    let _ = writeln!(o, "plant = tf([{}], [{}], 'InputDelay', {});", list(&s.plant.num, " "), list(&s.plant.den, " "), num(s.plant.delay));
    let _ = writeln!(o, "controller = tf([{}], [{}]);", list(&c.num, " "), list(&c.den, " "));
    o.push_str("L = controller * plant;\nfigure; margin(L); grid on\n\n");
    let (t, what) = answer(s);
    let _ = writeln!(o, "% {what}\nclosed = tf([{}], [{}]);\nfigure; step(closed); grid on", list(&t.num, " "), list(&t.den, " "));
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::{Feedforward, Limits, Pid};
    use crate::sim::{Scenario, simulate_ideal, step_response};

    /// The scripts for python-control and MATLAB contain the same loop that the app draws.
    #[test]
    fn the_check_scripts_know_everything_that_acts_on_the_reference() {
        let plant = crate::parse::parse("4/(s(0.3s+1)(0.02s+1))").unwrap();
        let controller = Controller {
            feedforward: Feedforward { reference: 0.1, velocity: 0.2, acceleration: 0.0 },
            reference_filter: 0.05,
            ..Controller::from_pid(Pid { b: 0.4, ..Pid::new(1.5, 0.8, 0.3, 0.02) })
        };
        let recipe = controller.digital(0.001, Limits::NONE).unwrap();
        let s = Subject { name: "", plant: &plant, controller: &controller, recipe: &recipe, note: "" };
        let a = step_response(&answer(&s).0, 5.0, 5000).unwrap();
        let b = simulate_ideal(&plant, &controller, &Scenario { duration: 5.0, ..Default::default() }).unwrap();
        for i in (0..a.len()).step_by(100) {
            let j = b.t.partition_point(|t| *t < a.t[i] - 1e-9).min(b.len() - 1);
            assert!((a.y[i] - b.y[j]).abs() < 4e-3, "{}: {} {}", a.t[i], a.y[i], b.y[j]);
        }
        // An acceleration that no controller could give is left out, and the script says so.
        let c = Controller { feedforward: Feedforward { acceleration: 1.0, ..Default::default() }, reference_filter: 0.0, ..controller.clone() };
        let short = crate::parse::parse("1/(s+1)").unwrap();
        for l in [Language::PythonCheck, Language::Matlab] {
            assert!(generate(&Subject { controller: &c, plant: &short, ..s }, l).contains("without the feedforward"));
        }
    }
}
