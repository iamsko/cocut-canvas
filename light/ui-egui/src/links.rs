//! External link helpers (third-party links disabled in CoCut Develop).

pub const APP: &str = "develop";
pub const DISCORD: &str = "";
pub const WEBSITE: &str = "";
pub const APP_PAGE: &str = "";
pub const GITHUB: &str = "";
pub const HELP: &str = "";
pub const FEEDBACK: &str = "";

/// External links list (empty in CoCut Develop).
pub const LINKS: &[(&str, &str, &str)] = &[];

/// The URL behind a link command id.
pub fn url_of(cmd: &str) -> Option<&'static str> {
    LINKS.iter().find(|(id, _, _)| *id == cmd).map(|(_, _, u)| *u)
}

/// Open `url` in the user's browser (through the host's `open_url` service).
pub fn open(app: &mut crate::LightcraftApp, url: &str) -> Result<serde_json::Value, String> {
    if url.is_empty() {
        return Err("external links are disabled".into());
    }
    let open = app.services.open_url.as_mut().ok_or("can't open links here")?;
    open(url)?;
    Ok(serde_json::json!({ "url": url }))
}
