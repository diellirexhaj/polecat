#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    use polecat::app::App;
    use polecat::shot::Shot;

    let mut size = [1440.0, 900.0];
    let mut shot = None;
    let mut script = String::new();
    let mut open = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--shot" => shot = args.next(),
            "--do" => script = args.next().unwrap_or_default(),
            "--size" => {
                let v: Vec<f32> = args.next().unwrap_or_default().split('x').filter_map(|x| x.parse().ok()).collect();
                if let [w, h] = v[..] {
                    size = [w, h];
                }
            }
            "--version" | "-V" => {
                println!("polecat {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("polecat [FILE]\n\nOpens a project (.polecat) or a recording (.csv).\n\n  --shot OUT.png [--do \"step design; tab numbers\"] [--size 1440x900]   saves a picture of the window");
                return Ok(());
            }
            _ => open = Some(a),
        }
    }
    let mut view = egui::ViewportBuilder::default().with_title("Polecat").with_app_id("polecat").with_inner_size(size).with_min_inner_size([900.0, 600.0]).with_icon(polecat::theme::window_icon());
    if shot.is_some() {
        view = view.with_active(false);
    }
    // A picture must not depend on how somebody has left the window, and must not change that either.
    let own = shot.is_some().then(|| std::env::temp_dir().join(format!("polecat-shot-{}.ron", std::process::id())));
    let options = eframe::NativeOptions { viewport: view, persist_window: shot.is_none(), persistence_path: own.clone(), centered: shot.is_none(), ..Default::default() };
    let result = eframe::run_native(
        "Polecat",
        options,
        Box::new(move |cc| {
            let mut app = if shot.is_some() {
                let set = polecat::state::Settings { welcome: false, ..Default::default() };
                App::with(&cc.egui_ctx, None, set)
            } else {
                App::new(cc)
            };
            if let Some(f) = open {
                polecat::files::open_path(&cc.egui_ctx, &mut app.s, &f);
            }
            app.shot = shot.map(|f| Shot::new(&f, &script));
            Ok(Box::new(app))
        }),
    );
    if let Some(f) = own {
        let _ = std::fs::remove_file(f);
    }
    result
}

#[cfg(target_arch = "wasm32")]
fn main() {
    polecat::web::start();
}
