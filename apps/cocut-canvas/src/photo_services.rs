//! The platform services the Photo studio runs on: the system's file panels, the document codecs, atomic file writes,
//! the clipboard, and a preferences store of CoCut Canvas's own.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use craft::dialogs::service::FileService;
use craft::host::Wake;
use craft::platform::clipboard::{Clipboard, ClipboardImage, SystemClipboard};
use craft::settings::SettingsStore;
use photocraft_engine::prefs::SavedPrefs;
use photocraft_raster::Interrupt;
use photocraft_ui_egui::{FileStamp, Services};


/// Names the folder preferences and workspaces are kept in, in place of the user's own: an empty or disposable
/// profile for a test run.
const PROFILE_VAR: &str = "COCUT_CANVAS_PROFILE";

/// Where the Photo studio keeps its preferences, workspaces and recent files. `None` when the system names no folder
/// for app data: they then last only for the session.
fn profile_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(PROFILE_VAR).filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    // Beside the mods folder, in the CoCut app-data folder.
    Some(cocut_mods::default_user_mods_dir()?.parent()?.join("canvas"))
}

fn settings() -> (SettingsStore<SavedPrefs>, craft::settings::LoadReport) {
    match profile_dir() {
        Some(dir) => SettingsStore::open_at(dir.join("photo")),
        None => SettingsStore::open(craft::settings::Location::Memory),
    }
}

/// The services of the desktop app.
pub fn desktop(ctx: &egui::Context) -> Services {
    let wake = ctx.clone();
    let (files, panels) = FileService::new(Wake::new(move || wake.request_repaint()));
    let mut services = Services {
        files: Some(Arc::new(files)),
        file_panels: Some(panels),
        settings: Some(settings()),
        open_url: Some(Box::new(craft::platform::open::open_external)),
        trash: Some(Box::new(|path| craft::platform::trash::move_to_trash(Path::new(path)))),
        is_wayland: std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()),
        ..codecs_and_files()
    };
    add_clipboard(&mut services);
    services
}

/// The codecs and the file access, without a window, a clipboard or a preferences store.
fn codecs_and_files() -> Services {
    Services {
        import: Some(Box::new(|name, bytes, options| {
            let result = photocraft_io::import_with_options(name, bytes, options).map_err(|e| e.to_string())?;
            Ok((result.document, result.warnings))
        })),
        export: Some(Box::new(|doc, name, settings| {
            let result = photocraft_io::export(doc, name, &settings.io_options()).map_err(|e| e.to_string())?;
            Ok((result.bytes, result.warnings))
        })),
        write: Some(Box::new(|path, bytes| craft::atomic::atomic_write(Path::new(path), bytes).map_err(|e| e.to_string()))),
        write_new: Some(Box::new(|path, bytes| craft::atomic::write_new(Path::new(path), bytes).map_err(|e| e.to_string()))),
        save_file: Some(Arc::new(|doc, path, settings, ctl| {
            ctl.check()?;
            let cancelled = || ctl.check().is_err();
            let progress = |fraction: f32| ctl.progress(fraction * 0.9, "");
            let interrupt = Interrupt::new(&cancelled, &progress);
            let result = photocraft_io::export_with(doc, path, &settings.io_options(), &interrupt).map_err(|e| e.to_string())?;
            // Cancelling works up to here; from here on the file is replaced whole or not at all.
            ctl.commit()?;
            craft::atomic::atomic_write(Path::new(path), &result.bytes).map_err(|e| e.to_string())?;
            Ok(result.warnings)
        })),
        file_stamp: Some(Box::new(|path| {
            let meta = std::fs::metadata(path).ok()?;
            Some(FileStamp { len: meta.len(), modified: meta.modified().ok() })
        })),
        same_file: Some(Box::new(|a, b| {
            let canonical = std::fs::canonicalize(b).ok();
            craft::platform::open::same_file(Path::new(a), Path::new(b), canonical.as_deref())
        })),
        ..Services::default()
    }
}

/// One clipboard connection behind every clipboard service.
fn add_clipboard(services: &mut Services) {
    let clipboard = Rc::new(RefCell::new(Clipboard::new(SystemClipboard::new())));
    let set = clipboard.clone();
    services.clipboard_set_image = Some(Box::new(move |width, height, rgba| {
        let image = ClipboardImage { width, height, rgba: rgba.to_vec() };
        set.borrow_mut().write_image(&image).map(|_| ()).map_err(|e| e.to_string())
    }));
    let get = clipboard.clone();
    services.clipboard_get_image = Some(Box::new(move || {
        let image = get.borrow_mut().read_image().map_err(|e| e.to_string())?;
        Ok(image.map(|image| (image.width, image.height, image.rgba)))
    }));
    services.clipboard_get_text = Some(Box::new(move || clipboard.borrow_mut().read_text().map_err(|e| e.to_string())));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layered document written by Save and read by Open keeps its layers and size.
    #[test]
    fn a_saved_document_opens_again_with_its_layers() {
        let dir = std::env::temp_dir().join(format!("cocut-canvas-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("layers.psd");
        let path = path.to_str().unwrap();
        let ctx = egui::Context::default();
        let mut host = photocraft_ui_egui::PhotoHost::new(ctx).with_services(codecs_and_files());
        let app = host.app_mut();
        app.session.execute("file.new", serde_json::json!({"width": 64, "height": 48})).unwrap();
        app.session.execute("layer.new.layer", serde_json::json!({"name": "Ink"})).unwrap();
        let layers = app.session.active().unwrap().doc.layers.len();
        let mut services = codecs_and_files();
        let export = services.export.take().unwrap();
        let (bytes, _) = export(&app.session.active().unwrap().doc, path, &Default::default()).unwrap();
        services.write.as_mut().unwrap()(path, &bytes).unwrap();
        let import = services.import.take().unwrap();
        let (doc, _) = import(path, &std::fs::read(path).unwrap(), &Default::default()).unwrap();
        assert_eq!((doc.size.width, doc.size.height), (64, 48));
        assert_eq!(doc.layers.len(), layers);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
