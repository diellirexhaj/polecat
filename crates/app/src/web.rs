//! What the browser needs: starting, downloads, and files that people choose or drop.

use egui::{Context, DroppedFileHandle};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

thread_local! {
    /// Files that have been read and wait to be opened.
    static MAILBOX: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

/// Files larger than this are not recordings of a machine.
const LARGEST: f64 = 200.0 * 1024.0 * 1024.0;

fn document() -> Option<web_sys::Document> {
    web_sys::window()?.document()
}

/// Shows a sentence in place of the loading note, for people whose browser cannot run the app.
fn say(text: &str) {
    if let Some(e) = document().and_then(|d| d.get_element_by_id("note")) {
        e.set_text_content(Some(text));
    }
}

pub fn start() {
    spawn_local(async {
        let canvas = document().and_then(|d| d.get_element_by_id("polecat")).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
        let Some(canvas) = canvas else {
            return say("The page is incomplete: the drawing area is missing.");
        };
        let run = eframe::WebRunner::new().start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(crate::app::App::new(cc))))).await;
        match run {
            Ok(()) => {
                if let Some(e) = document().and_then(|d| d.get_element_by_id("note")) {
                    e.remove();
                }
            }
            Err(e) => say(&format!("Polecat could not start here. It needs WebGL. ({e:?})")),
        }
    });
}

/// Gives the browser a file to save.
pub fn download(name: &str, bytes: &[u8]) {
    let _ = try_download(name, bytes);
}

fn try_download(name: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let a: web_sys::HtmlAnchorElement = document().ok_or("no page")?.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    web_sys::Url::revoke_object_url(&url)
}

/// Lets people choose a file. The content arrives later in the mailbox.
pub fn choose(ctx: Context, endings: &str) {
    let _ = try_choose(ctx, endings);
}

fn try_choose(ctx: Context, endings: &str) -> Result<(), JsValue> {
    let input: web_sys::HtmlInputElement = document().ok_or("no page")?.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_accept(endings);
    let from = input.clone();
    let chosen = Closure::once_into_js(move || {
        let Some(f) = from.files().and_then(|l| l.get(0)) else { return };
        spawn_local(async move {
            if f.size() <= LARGEST
                && let Ok(b) = JsFuture::from(f.array_buffer()).await
            {
                put(&ctx, f.name(), js_sys::Uint8Array::new(&b).to_vec());
            }
        });
    });
    input.set_onchange(Some(chosen.unchecked_ref()));
    input.click();
    Ok(())
}

/// Reads a file that was dropped into the window. It arrives later in the mailbox.
pub fn read(ctx: Context, file: DroppedFileHandle) {
    spawn_local(async move {
        let name = file.path().to_string_lossy().into_owned();
        if let Ok(b) = file.bytes_async().await {
            put(&ctx, name, b);
        }
    });
}

fn put(ctx: &Context, name: String, bytes: Vec<u8>) {
    MAILBOX.with_borrow_mut(|m| m.push((name, bytes)));
    ctx.request_repaint();
}

pub fn arrived() -> Vec<(String, Vec<u8>)> {
    MAILBOX.with_borrow_mut(std::mem::take)
}
