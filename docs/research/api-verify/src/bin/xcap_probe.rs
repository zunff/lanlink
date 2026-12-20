use std::time::Instant;

fn main() {
    let t0 = Instant::now();
    let monitors = match xcap::Monitor::all() {
        Ok(m) => m,
        Err(e) => {
            println!("Monitor::all error: {e}");
            return;
        }
    };
    println!("Monitor::all -> {} monitors in {:?}", monitors.len(), t0.elapsed());
    for m in &monitors {
        println!(
            "id={:?} name={:?} friendly={:?} x={:?} y={:?} w={:?} h={:?} scale={:?} primary={:?}",
            m.id(),
            m.name(),
            m.friendly_name(),
            m.x(),
            m.y(),
            m.width(),
            m.height(),
            m.scale_factor(),
            m.is_primary()
        );
    }
    if let Some(m) = monitors.iter().find(|m| m.is_primary().unwrap_or(false)).or(monitors.first()) {
        for i in 0..3 {
            let t = Instant::now();
            match m.capture_image() {
                Ok(img) => {
                    println!(
                        "capture #{i}: {}x{} in {:?}",
                        img.width(),
                        img.height(),
                        t.elapsed()
                    );
                    if i == 0 {
                        let path = std::env::temp_dir().join("ll-xcap-probe.png");
                        let _ = img.save(&path);
                        println!("saved {}", path.display());
                    }
                }
                Err(e) => println!("capture #{i} error: {e}"),
            }
        }
    }
    // spawn_blocking path (Monitor created inside the closure: !Send on Windows)
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let r = rt.block_on(async {
        tokio::task::spawn_blocking(|| {
            let m = xcap::Monitor::all()?
                .into_iter()
                .find(|m| m.is_primary().unwrap_or(false))
                .ok_or_else(|| xcap::XCapError::new("no primary"))?;
            let img = m.capture_image()?;
            xcap::XCapResult::Ok((img.width(), img.height()))
        })
        .await
    });
    println!("spawn_blocking result: {r:?}");

    // enigo read-only probe (no input is synthesized)
    match enigo::Enigo::new(&enigo::Settings::default()) {
        Ok(enigo) => {
            use enigo::Mouse;
            println!("enigo main_display={:?} location={:?}", enigo.main_display(), enigo.location());
        }
        Err(e) => println!("Enigo::new error: {e:?}"),
    }
}
