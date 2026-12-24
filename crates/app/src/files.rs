//! Opening and saving. On the desktop with the dialogs of the system, in the browser as a download.

use crate::panels::Import;
use crate::state::State;
use polecat_core::ident::read_table;
use polecat_core::project::Project;

pub const ENDING: &str = "polecat";

/// Takes a file whose content is already here, whatever it is.
pub fn take(ctx: &egui::Context, s: &mut State, name: &str, path: Option<String>, bytes: &[u8]) {
    let text = read_text(bytes);
    if text.trim_start_matches('\u{feff}').trim_start().starts_with('{') {
        match Project::from_json(&text) {
            Ok(p) => {
                s.open(p, path.clone(), &format!("Opened {name}"));
                if let Some(p) = path {
                    remember(s, p);
                }
                s.tell(ctx, format!("Opened {name}"));
            }
            Err(e) => s.tell(ctx, e),
        }
        return;
    }
    match read_table(&text) {
        Ok(t) => {
            let short = name.rsplit_once('.').map_or(name, |x| x.0);
            s.import = Some(Import::new(short, t));
            s.set.step = crate::state::Step::Machine;
            s.origin = crate::state::Origin::Measured;
            s.set.left = true;
        }
        Err(e) => s.tell(ctx, e),
    }
}

/// Text in the encodings that programs for tables write: UTF-8, UTF-16, or the old one of Windows.
fn read_text(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].as_chunks().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    match b {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => std::str::from_utf8(b).map_or_else(|_| b.iter().map(|c| *c as char).collect(), String::from),
    }
}

/// Short sign of a text, to notice when a file has changed.
pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

pub fn remember(s: &mut State, path: String) {
    s.set.recent.retain(|p| *p != path);
    s.set.recent.insert(0, path);
    s.set.recent.truncate(8);
}

/// Files that were dropped into the window.
#[cfg(not(target_arch = "wasm32"))]
pub fn drop(ctx: &egui::Context, s: &mut State) {
    let files = ctx.input(|i| i.raw.dropped_files.clone());
    for f in files {
        open_path(ctx, s, &f.path().to_string_lossy());
    }
}

/// In the browser the content arrives later, so it waits in a mailbox.
#[cfg(target_arch = "wasm32")]
pub fn drop(ctx: &egui::Context, s: &mut State) {
    for f in ctx.input(|i| i.raw.dropped_files.clone()) {
        crate::web::read(ctx.clone(), f);
    }
    for (name, bytes) in crate::web::arrived() {
        take(ctx, s, &name, None, &bytes);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod place {
    use super::*;
    use crate::state::Place;
    use std::path::Path;

    /// Files larger than this are not recordings of a machine.
    const LARGEST: u64 = 200 << 20;

    pub fn open_path(ctx: &egui::Context, s: &mut State, path: &str) {
        let name = Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned());
        let size = std::fs::metadata(path).map(|m| m.len());
        if size.is_ok_and(|n| n > LARGEST) {
            return s.tell(ctx, format!("{name} is too large"));
        }
        match std::fs::read(path) {
            Ok(b) => take(ctx, s, &name, Some(path.into()), &b),
            Err(e) => {
                s.set.recent.retain(|p| p != path);
                s.tell(ctx, format!("{name} cannot be read: {e}"));
            }
        }
    }

    pub fn open(ctx: &egui::Context, s: &mut State) {
        let d = rfd::FileDialog::new().set_title("Open").add_filter("Polecat project", &[ENDING, "json"]).add_filter("Recording", &["csv", "txt", "tsv", "dat", "log"]).add_filter("All files", &["*"]);
        if let Some(p) = d.pick_file() {
            open_path(ctx, s, &p.to_string_lossy());
        }
    }

    pub fn open_table(ctx: &egui::Context, s: &mut State) {
        let d = rfd::FileDialog::new().set_title("Load a recording").add_filter("Tables", &["csv", "txt", "tsv", "dat", "log"]).add_filter("All files", &["*"]);
        if let Some(p) = d.pick_file() {
            open_path(ctx, s, &p.to_string_lossy());
        }
    }

    /// Writes beside the target first, so that a full disk never leaves half a project behind.
    fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut near = path.as_os_str().to_owned();
        near.push(".new");
        let near = Path::new(&near);
        std::fs::write(near, bytes)?;
        std::fs::rename(near, path).inspect_err(|_| {
            let _ = std::fs::remove_file(near);
        })
    }

    pub fn save(ctx: &egui::Context, s: &mut State, name: &str, bytes: &[u8], what: &str) -> Option<String> {
        let ending = name.rsplit_once('.').map_or("txt", |x| x.1);
        let p = rfd::FileDialog::new().set_title("Save").set_file_name(name).add_filter(what, &[ending]).save_file()?;
        match write(&p, bytes) {
            Ok(()) => {
                s.tell(ctx, format!("Saved {}", p.file_name().unwrap_or_default().to_string_lossy()));
                Some(p.to_string_lossy().into_owned())
            }
            Err(e) => {
                s.tell(ctx, format!("This could not be saved: {e}"));
                None
            }
        }
    }

    /// After a start: the project comes from the memory of the program, its file may say something else by now.
    pub fn find_again(ctx: &egui::Context, s: &mut State, file: String, sign: u64) {
        let disk = std::fs::read_to_string(&file).ok().and_then(|t| Project::from_json(&t).ok());
        let same = disk.as_ref().is_some_and(|d| fingerprint(&d.to_json()) == sign);
        if disk.is_some() && !same {
            s.tell(ctx, "The file of this project was changed by another program. Open it again to get that version");
        }
        s.place = Place { loose: !same, saved: disk.filter(|_| same), file: Some(file) };
    }

    pub fn save_project(ctx: &egui::Context, s: &mut State, ask: bool) {
        s.settle(false);
        let text = s.project.to_json();
        if let Some(f) = s.place.file.as_ref().filter(|_| !ask) {
            // Somebody else's work in the same file is worth a question.
            let disk = std::fs::read_to_string(f).ok().and_then(|t| Project::from_json(&t).ok());
            if disk.is_some_and(|d| d != s.project && Some(&d) != s.place.saved.as_ref()) {
                return s.tell(ctx, "Not saved: another program has changed this file meanwhile. Use “Save as…”, or open the file again");
            }
        }
        let path = match s.place.file.clone().filter(|_| !ask) {
            Some(p) => match write(Path::new(&p), text.as_bytes()) {
                Ok(()) => {
                    s.tell(ctx, "Saved");
                    Some(p)
                }
                Err(e) => {
                    s.tell(ctx, format!("This could not be saved: {e}"));
                    None
                }
            },
            None => {
                let name = format!("{}.{ENDING}", clean(&s.project.name));
                save(ctx, s, &name, text.as_bytes(), "Polecat project")
            }
        };
        if let Some(p) = path {
            s.mark_saved(Some(p.clone()));
            remember(s, p);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_project_comes_back_as_it_was_saved() {
            let dir = std::env::temp_dir().join(format!("polecat-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("a project é.polecat");
            let ctx = egui::Context::default();
            let mut s = State::new(Project::for_machine("arm"), Default::default());
            s.place.file = Some(path.to_string_lossy().into_owned());
            save_project(&ctx, &mut s, false);
            let before = s.project.clone();
            let mut t = State::new(Project::default(), Default::default());
            open_path(&ctx, &mut t, &path.to_string_lossy());
            assert_eq!(t.project, before);
            assert_eq!(t.place.file, s.place.file);
            assert!(!t.changed_since_save());
            t.project.controller.pid.kp = 9.0;
            t.settle(false);
            assert!(t.changed_since_save());
            open_path(&ctx, &mut t, "does/not/exist.csv");
            assert!(t.toast.as_ref().unwrap().0.contains("cannot be read"));

            // Undo leads back to the project before, and saving that must not touch this file.
            t.go_back();
            t.go_back();
            assert_eq!((t.project.clone(), t.place.file.clone()), (Project::default(), None));
            t.go_forward();
            assert_eq!((&t.project, &t.place.file), (&before, &s.place.file));
            assert!(!t.changed_since_save());

            // A change that another program has made stays.
            let mut other = before.clone();
            other.notes = "from somewhere else".into();
            std::fs::write(&path, other.to_json()).unwrap();
            t.project.controller.pid.kp = 7.0;
            save_project(&ctx, &mut t, false);
            assert!(t.toast.as_ref().unwrap().0.starts_with("Not saved"));
            assert!(std::fs::read_to_string(&path).unwrap().contains("somewhere else"));

            // The same after a new start.
            let file = path.to_string_lossy().into_owned();
            let mut u = State::new(t.project.clone(), Default::default());
            find_again(&ctx, &mut u, file.clone(), fingerprint(&before.to_json()));
            assert!(u.changed_since_save());
            save_project(&ctx, &mut u, false);
            assert!(std::fs::read_to_string(&path).unwrap().contains("somewhere else"));
            let mut v = State::new(other.clone(), Default::default());
            find_again(&ctx, &mut v, file, fingerprint(&other.to_json()));
            assert!(!v.changed_since_save());
            v.project.controller.pid.kp = 8.0;
            save_project(&ctx, &mut v, false);
            assert_eq!(Project::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap(), v.project);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod place {
    use super::*;

    pub fn open_path(ctx: &egui::Context, s: &mut State, _path: &str) {
        s.tell(ctx, "Drop the file into the window instead");
    }
    pub fn open(ctx: &egui::Context, _s: &mut State) {
        crate::web::choose(ctx.clone(), ".polecat,.json,.csv,.txt,.tsv,.dat,.log");
    }
    pub fn open_table(ctx: &egui::Context, _s: &mut State) {
        crate::web::choose(ctx.clone(), ".csv,.txt,.tsv,.dat,.log");
    }
    pub fn save(ctx: &egui::Context, s: &mut State, name: &str, bytes: &[u8], _what: &str) -> Option<String> {
        crate::web::download(name, bytes);
        s.tell(ctx, format!("{name} is in your downloads"));
        Some(name.into())
    }
    pub fn save_project(ctx: &egui::Context, s: &mut State, _ask: bool) {
        let name = format!("{}.{ENDING}", clean(&s.project.name));
        let text = s.project.to_json();
        save(ctx, s, &name, text.as_bytes(), "");
        s.mark_saved(None);
    }
}

pub use place::*;

/// Name without the characters that some systems do not allow in files.
pub fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_end_matches('.').to_string();
    if s.is_empty() { "Design".into() } else { s }
}

#[cfg(test)]
mod names {
    #[test]
    fn tables_come_in_many_encodings() {
        let t = "Zeit;Temperatur (°C)";
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(t.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let old: Vec<u8> = t.chars().map(|c| c as u8).collect();
        for b in [t.as_bytes(), &wide, &old] {
            assert_eq!(super::read_text(b), t);
        }
    }

    #[test]
    fn file_names_are_allowed_everywhere() {
        assert_eq!(super::clean("a/b: c?"), "a b c");
        assert_eq!(super::clean("..."), "Design");
        assert_eq!(super::clean("DC motor, speed"), "DC motor, speed");
    }
}
