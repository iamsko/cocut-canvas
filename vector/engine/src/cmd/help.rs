//! Help links (disabled external third-party links inside CoCut).

use serde_json::{Value, json};

use super::{CommandSpec, Result, always, cmd};

pub const APP_ID: &str = "cocut-vector";
pub const DISCORD_URL: &str = "";
pub const WEBSITE_URL: &str = "";

pub fn app_page_url() -> String {
    String::new()
}

pub fn github_url() -> String {
    String::new()
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "help.discord", "Community", ["Help"], None, "{} → {url}", always, |_, _| url(String::new())),
        cmd!(query "help.website", "CoCut", ["Help"], None, "{} → {url}", always, |_, _| url(String::new())),
        cmd!(query "help.appPage", "Vector", ["Help"], None, "{} → {url}", always, |_, _| url(String::new())),
        cmd!(query "help.github", "Documentation", ["Help"], None, "{} → {url}", always, |_, _| url(String::new())),
        cmd!(query "help.links", "Links", [], None, "{} → {discord, website, appPage, github}", always, |_, _| {
            Ok(json!({ "discord": "", "website": "", "appPage": "", "github": "" }))
        }),
    ]
}

fn url(u: String) -> Result<Value> {
    Ok(json!({ "url": u }))
}
